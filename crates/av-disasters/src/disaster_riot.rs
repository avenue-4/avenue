//! The statics of this module: the random generator `sRandom` and the riot leader controller name format.

use ::av_lib::load_save::write_serializable_rc;
use std::sync::{Mutex, MutexGuard};

use av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::class_registry::GuidClock;
use framework::random::Random;

/// XOR mask applied to `sRandom`'s seed. When the date's julian day is 0, the seed is this mask alone.
pub const RANDOM_SEED_XOR: u32 = 0x4c09_c187;

/// Format string for riot leader controller names, `riot_leader_%d`. It lives for the whole program.
pub const RIOT_LEADER_CONTROLLER_NAME_FORMAT: &str = "riot_leader_%d";

/// Shared random generator. [`static_init`] seeds it at startup; if that never ran, the first use seeds it from the wall clock. The seed always comes from the clock.
static RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Static setup seeds `sRandom` with a single RNG construction. The seed is the local time counted as a program-start generator's, `XORed` with [`RANDOM_SEED_XOR`], or the XOR mask alone when the date's julian day is 0 ([`static_random_seed`], shared with the lot occupant initializers). The riot leader name format is a constant here. The other header constants this setup fills (kPercentageZero/OneHundred, `k_zero/k_one`, kColorToLuminance, kColor*, kColorARGB8*) are Rust constants defined where their types live (`av_audio::audio_listener`, `av_scene3d::utilities`), not in this file.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(Random::new(seed).game_static());
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

// Instance and manager types for riot disasters.

use ::av_lib::load_save_help::{LoadError, TimerStream, read_rz_timer, read_u32_checked, write_rz_timer};
use ::av_lib::spiral_iterator::SpiralIterator;
use av_api::msg::{self, match_msg};
use av_api::prelude::ctx;
use av_iface::TrafficNetworkMap_TileInfo;
use av_iface::sl;
use av_iface::{
    AutomatonInterface, DisasterInstance, DisasterManagerInterface, EngineString, GridPoint, IStream,
    NetworkManager_eNetworkType, NetworkOccupantInterface, OStream, Object, PersistResourceKey,
    PropertyHolderInterface, ResExemplarInterface, ResponseCurve, Serializable, Vector3,
};
use av_win::controls::value_support::{Timer, timer_units};
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::disaster_layer::DisasterManager;

/// Both riot classes report the disaster ID `0xca380b06` from `GetID()`.
pub const RIOT_DISASTER_ID: u32 = 0xca38_0b06;
/// Class ID of the riot disaster manager, as returned by `GetCLSID()`.
pub const CLSID_DISASTER_MANAGER_RIOT: u32 = 0x4a38_206c;
/// Class ID of the riot disaster instance, as returned by `GetCLSID()`.
pub const CLSID_DISASTER_INSTANCE_RIOT: u32 = 0x4a38_206d;
/// Tuning exemplar key `0x29b6c6706534284a`, read by both riot classes when loading tuning parameters. It names instance CLSID `0x4a38206d`.
pub const RIOT_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x29b6_c670, instance_id: 0x4a38_206d };
/// IID `GetResource` asks for (`0xa52160f5`).
pub const IID_RIOT_TUNING_EXEMPLAR: u32 = 0xa521_60f5;
/// Instance tuning property holding the riot level count, read when tuning is loaded.
pub const PROP_RIOT_LEVEL_COUNT: u32 = 0xea40_0620;
pub const PROP_RIOT_LEVEL_THRESHOLD: u32 = 0xea40_0621;
pub const PROP_RIOT_F84: u32 = 0xea40_0622;
pub const PROP_RIOT_LEADERS_PER_LEVEL: u32 = 0xea40_0623;
pub const PROP_RIOT_POLICE_CURVE: u32 = 0xea40_0624;
pub const PROP_RIOT_FC0: u32 = 0xca82_1b8c;
/// Manager tuning property holding the maximum number of riot instances, read when tuning is loaded.
pub const PROP_RIOT_MAX_INSTANCES: u32 = 0xcadb_6b3e;
pub const PROP_RIOT_MAX_LEADERS: u32 = 0x2adb_6b6d;
/// History record of a riot start (`UpdatePhase`, `0xaa8c87c7`, count 1).
pub const HISTORY_RIOT: u32 = 0xaa8c_87c7;
/// Automaton type created for a riot leader's pedestrian.
pub const RIOT_LEADER_AUTOMATON_TYPE: u32 = 0x4107;
/// AnimationTickManagerInterface priority (`movl $0xc0`, Init/Shutdown).
pub const RIOT_TICK_PRIORITY: u32 = 0xc0;
/// `SerializableVersion` of Write/Read.
pub const RIOT_STREAM_VERSION: u16 = 2;
/// AutomatonInterface's IID for `ReadSerializable` (`0xa9b40f05`, Read).
pub const IID_AUTOMATON_READ: u32 = 0xa9b4_0f05;
/// NetworkOccupantInterface's IID for `ReadSerializable` (`0xa821ef94`, Read).
pub const IID_NETWORK_OCCUPANT_READ: u32 = 0xa821_ef94;

/// Static default for the manager's maximum number of riot instances, 3.
pub static RIOT_MAX_INSTANCES: AtomicU32 = AtomicU32::new(3);
/// Static default for the maximum number of riot leaders, 5.
pub static RIOT_MAX_LEADERS: AtomicU32 = AtomicU32::new(5);
/// Set once the instance's static one-time setup has run, and cleared on static shutdown.
pub static STATIC_INITIALIZED: AtomicBool = AtomicBool::new(false);

fn city() -> Rc<dyn av_iface::CityInterface> {
    ctx().city()
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_u8;

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int,
/// `std::vector`<unsigned int>&): the variant's `GetCount` values of `RefUint32` replace `out`;
/// absent property, false and `out` unchanged.
fn prop_u32_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint32_values();
    true
}

/// Evaluates the response curve at `x`. The curve is built from its points, since the interface type has no output lookup yet.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let mut pts: Vec<GridPoint<f32>> = Vec::new();
    c.get_response_curve_data(&mut pts);
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        pts.iter().map(|p| ::av_lib::response_curve::CurveControlPoint { x: p.x, y: p.y }).collect();
    let mut l = ::av_lib::response_curve::ResponseCurve::new();
    l.set_data(&pts);
    l.get_output_value(x)
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si as cvttss2si32;

/// Integer floor of `v`, computed with the 1.5 * 2^23 magic-number rounding trick. One is then added when the result plus one, as a float, equals `v`. A NaN input takes the first branch.
/// Used inline by Update.
fn magic_floor(v: f32) -> i32 {
    let n = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let lo = n.wrapping_sub(0x4b40_0000);
    let hi = n.wrapping_add(0xb4c0_0001u32.cast_signed());
    if (hi.to_f32_lossy()) == v { hi } else { lo }
}

/// Largest leader count a save may announce.
const MAX_SAVED_RIOT_LEADERS: u32 = 1 << 16;

/// The timer (`Timer`), with the operators of `LoadSaveHelp` (Write/Read).
pub struct RiotTimer(pub Timer);

impl TimerStream for RiotTimer {
    fn reset(&mut self) {
        self.0.reset();
    }
    fn set_units(&mut self, units: u32) {
        self.0.set_units(units);
    }
    fn set_elapsed_time(&mut self, t: u64) {
        self.0.set_elapsed_time(t);
    }
    fn stop(&mut self) {
        self.0.stop();
    }
    fn start(&mut self) {
        self.0.start();
    }
    fn get_units(&self) -> u32 {
        self.0.get_units()
    }
    /// Elapsed time in the timer's units, as a u64. Unlike the original game, the timer only keeps
    /// a 32-bit count, so counts above 2^32 units (49 days in milliseconds) are not represented
    /// correctly.
    fn get_elapsed_time(&self) -> u64 {
        u64::from(self.0.get_elapsed_time())
    }
    fn is_timer_running(&self) -> bool {
        self.0.is_timer_running()
    }
}

/// Riot leader record, stored in the instance's leader list. It is 32 bytes.
#[derive(Clone, Default)]
pub struct RiotLeader {
    /// The automaton (`AutomatonInterface`). A reference is taken by `AddRiotLeader` and released when
    /// Update erases the leader.
    pub automaton: Option<Rc<dyn AutomatonInterface>>,
    /// The accumulated unrest.
    pub accum: i32,
    /// The current level (-1 none).
    pub level: i32,
    /// The highest level reached.
    pub max_level: i32,
    /// The road the leader stands on.
    pub network: Option<Rc<dyn NetworkOccupantInterface>>,
}

/// DisasterInstanceRiot (sizeof 0xc8).
pub struct DisasterInstanceRiot {
    /// Self handle: `as_instance`, `as_target` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The reference count. Its last release runs the destructor (Shutdown when started).
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data state (counts, phase, timer, tuning values, police curve).
    pub(crate) st: RefCell<RiotState>,
    /// A list of `RiotLeader` values, in list order.
    pub leaders: RefCell<Vec<RiotLeader>>,
    /// The timer (`Timer`). Kept outside [`RiotState`]: `Timer` holds `Cell`s, so it is not `Sync`.
    pub timer: RefCell<RiotTimer>,
    /// The riot manager. A reference is taken on it.
    pub manager: RefCell<Option<Rc<DisasterManagerRiot>>>,
}

/// Plain-data state of [`DisasterInstanceRiot`]; `Send + Sync`, so it never holds a handle.
pub struct RiotState {
    /// The cell counts along x and along z (set by Init).
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    pub initialized: bool,
    /// The phase: 0 starting, 1 active, 3 over.
    pub phase: i32,
    /// The elapsed second of the next update.
    pub next_update: u32,
    /// The number of riot levels (0xea400620, default 6).
    pub level_count: u32,
    /// Unrest per level (0xea400621, default 30).
    pub level_threshold: u32,
    /// (0xea400622, default 3; read by nobody here).
    pub tuning_value_84: u32,
    /// New leaders per level (0xea400623).
    pub leaders_per_level: Vec<u32>,
    /// Police power -> riot curve (0xea400624).
    pub police_curve: ResponseCurve,
    /// (0xca821b8c): the zoom `RegisterDisasterLocation` gets (its 5th argument).
    pub location_zoom: u8,
}

impl Default for RiotState {
    fn default() -> Self {
        Self {
            cell_count_x: 0,
            cell_count_z: 0,
            initialized: false,
            phase: 0,
            next_update: 0,
            level_count: 0,
            level_threshold: 0,
            tuning_value_84: 0,
            leaders_per_level: Vec::new(),
            police_curve: ResponseCurve::new(),
            location_zoom: 0,
        }
    }
}

impl DisasterInstanceRiot {
    /// Creates an instance with an empty leader list, phase 0 and the timer created at 4. A 40-byte block of state is zeroed, the remaining counters start at zero, and the response curve starts empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(RiotState::default()),
            leaders: RefCell::new(Vec::new()),
            timer: RefCell::new(RiotTimer(Timer::new(timer_units::MILLISECONDS))),
            manager: RefCell::new(None),
        })
    }

    fn as_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn manager(&self) -> Rc<DisasterManagerRiot> {
        self.manager.borrow().clone().expect("cSC4DisasterInstanceRiot+0x50 null (the original does not test it)")
    }

    /// Returns this instance as an `DisasterInstance` interface.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.as_instance()
    }

    /// Always reports zero damaged occupants.
    pub fn get_damaged_occupants_count(&self) -> i32 {
        0
    }

    /// Loads tuning. Defaults are 6, 30 and 3, and the vector is reset to {0, 1, 0, 1, 0, 0}.
    /// The tuning exemplar is used without a null check; if it is missing the result is false.
    /// Otherwise reads the three u32 values, the vector and a u8 flag, then the response curve from property `0xea400624`. If that curve has no points, it uses (0, 0), (64, 0), (66, 1) and (256, 3).
    /// Releases the exemplar and returns the result.
    pub fn read_tuning_parameters(&self) -> bool {
        {
            let mut st = self.st.borrow_mut();
            st.level_count = 6;
            st.level_threshold = 30;
            st.tuning_value_84 = 3;
            st.leaders_per_level.clear();
            st.leaders_per_level.extend_from_slice(&[0, 1, 0, 1, 0, 0]);
        }
        let Some(ex) = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &RIOT_TUNING_KEY) else { return false };
        let h = ex.as_isc_property_holder().expect("ReadTuningParameters: null property holder");
        let mut v = self.st.borrow().level_count;
        prop_u32(&*h, PROP_RIOT_LEVEL_COUNT, &mut v);
        self.st.borrow_mut().level_count = v;
        let mut v = self.st.borrow().level_threshold;
        prop_u32(&*h, PROP_RIOT_LEVEL_THRESHOLD, &mut v);
        self.st.borrow_mut().level_threshold = v;
        let mut v = self.st.borrow().tuning_value_84;
        prop_u32(&*h, PROP_RIOT_F84, &mut v);
        self.st.borrow_mut().tuning_value_84 = v;
        let mut per_level = std::mem::take(&mut self.st.borrow_mut().leaders_per_level);
        prop_u32_vec(&*h, PROP_RIOT_LEADERS_PER_LEVEL, &mut per_level);
        self.st.borrow_mut().leaders_per_level = per_level;
        let mut b = self.st.borrow().location_zoom;
        prop_u8(&*h, PROP_RIOT_FC0, &mut b);
        self.st.borrow_mut().location_zoom = b;
        let mut c = std::mem::replace(&mut self.st.borrow_mut().police_curve, ResponseCurve::new());
        c.set_response_curve_data_from_key(&RIOT_TUNING_KEY, PROP_RIOT_POLICE_CURVE);
        if c.count == 0 {
            let pts = [
                GridPoint { x: 0.0f32, y: 0.0f32 },
                GridPoint { x: 64.0, y: 0.0 },
                GridPoint { x: 66.0, y: 1.0 },
                GridPoint { x: 256.0, y: 3.0 },
            ];
            c.set_response_curve_data(&pts);
        }
        self.st.borrow_mut().police_curve = c;
        drop(ex);
        true
    }

    /// Marks the network occupants of the 7x7 block of cells centred on (x, z), covering x-3..x+3 and z-3..z+3. Coordinates below 3 mark nothing, because the bounds are compared as unsigned.
    /// Each tile's occupant is passed to the manager's `AddRiotNetworkOccupant`. The occupant parameter is unused.
    pub fn mark_riot_network_occupants(&self, _occ: Option<&Rc<dyn NetworkOccupantInterface>>, x: i32, z: i32) {
        let mgr = self.manager.borrow().clone();
        let net = city().get_traffic_network().expect("spCity->GetTrafficNetwork() (not tested)");
        let read = |t: &Rc<TrafficNetworkMap_TileInfo>| t.network_occupant();
        let (x0, x1) = ((x.cast_unsigned()).wrapping_sub(3), (x.cast_unsigned()).wrapping_add(3));
        let (z0, z1) = ((z.cast_unsigned()).wrapping_sub(3), (z.cast_unsigned()).wrapping_add(3));
        let mut cx = x0;
        while cx <= x1 {
            let mut cz = z0;
            while cz <= z1 {
                if let Some(t) = net.safe_get_tile_info_at_cell(cx.cast_signed(), cz.cast_signed())
                    && let Some(o) = read(&t)
                {
                    mgr.as_ref().expect("+0x50 null (not tested)").add_riot_network_occupant(Some(&o));
                }
                cz = cz.wrapping_add(1);
            }
            cx = cx.wrapping_add(1);
        }
    }

    /// Static shutdown callback: clears the static-initialised flag. The parameter is unused.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        STATIC_INITIALIZED.store(false, Ordering::Relaxed);
        true
    }

    /// Initialises the instance once. Registers the static shutdown callback, then reads tuning and sets a flag to 1. Sets the cell counts and takes the riot manager from the disaster layer, adding a reference. Adds the instance to the manager's list and registers it as a tickable ATM object with mask `0xc0`. Starts the timer in seconds, then marks network occupants at the top-left cell of each leader's road. Returns true.
    pub fn init(&self) -> bool {
        if !STATIC_INITIALIZED.load(Ordering::Relaxed) {
            STATIC_INITIALIZED.store(true, Ordering::Relaxed);
            let app = ctx().sc4();
            app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        self.read_tuning_parameters();
        self.st.borrow_mut().initialized = true;
        let c = city();
        self.st.borrow_mut().cell_count_x = c.cell_count_x();
        self.st.borrow_mut().cell_count_z = c.cell_count_z();
        let layer = c.get_disaster_layer().expect("GetDisasterLayer (not tested)");
        if let Some(m) = layer.get_disaster_manager(RIOT_DISASTER_ID) {
            // The layer's riot manager is always the concrete riot manager.
            let m = DisasterManagerRiot::concrete_of(&m).expect("the layer's riot manager is not a riot manager");
            *self.manager.borrow_mut() = Some(m);
        }
        self.manager().add_instance_to_list_concrete(self.as_instance().as_ref());
        if let Some(atm) = crate::disaster_layer::sl_atm() {
            atm.add_tickable_object(self.as_target().as_ref(), RIOT_TICK_PRIORITY);
        }
        {
            let t = self.timer.borrow_mut();
            t.0.set_units(timer_units::SECONDS);
            t.0.start();
        }
        let n = self.leaders.borrow().len();
        for i in 0..n {
            let net = self.leaders.borrow()[i].network.clone();
            if let Some(net) = net {
                let occ = net.as_occupant().expect("AsOccupant (not tested)");
                let mut r = av_iface::GridRect::<i32>::default();
                occ.get_bounding_city_cells(&mut r);
                self.mark_riot_network_occupants(None, r.x1, r.y1);
            }
        }
        true
    }

    /// Advances the phase. In phase 0 with leaders present, moves to phase 1, tells the disaster layer the disaster has begun, and records history entry `0xaa8c87c7` with value 1. No null check on the warehouse.
    /// In phase 1 with no leaders, moves to phase 3. If there is a layer, unregisters the disaster locations and tells the layer the disaster has ended.
    pub fn update_phase(&self) {
        let n = self.leaders.borrow().len();
        let phase = self.st.borrow().phase;
        match phase {
            0 => {
                if n == 0 {
                    return;
                }
                self.st.borrow_mut().phase = 1;
                if let Some(layer) = city().get_disaster_layer() {
                    layer.disaster_has_begun(self.as_instance().as_ref());
                }
                let hw = ctx().history_warehouse();
                hw.record_history_data(HISTORY_RIOT, 1);
            }
            1 if n == 0 => {
                self.st.borrow_mut().phase = 3;
                if let Some(layer) = city().get_disaster_layer() {
                    layer.unregister_disaster_locations(self.as_instance().as_ref());
                    layer.disaster_has_ended();
                }
            }
            _ => {}
        }
    }

    /// Finds the nearest road-like tile to (x, z) by spiralling outwards over the grid bounds. Road, street and avenue occupants (types 0, 3 and 6) match. Returns the cell through x and z, and the occupant. Occupants are used without a null check. If nothing is found by ring 7, returns none.
    pub fn find_nearest_road_tile(&self, x: &mut i32, z: &mut i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let (mut cx, mut cz) = (*x, *z);
        let c = city();
        let net = c.get_traffic_network().expect("GetTrafficNetwork (not tested)");
        let nx = c.cell_count_x();
        let mut x1 = nx - 1;
        let nz = c.cell_count_z();
        let mut z1 = nz - 1;
        if nx <= 0 {
            x1 = 0;
        }
        if nz <= 0 {
            z1 = 0;
        }
        let mut it = SpiralIterator {
            cur_x: cx,
            cur_z: cz,
            leg_end_x: cx + 1,
            leg_end_z: cz,
            min_x: 0,
            min_z: 0,
            max_x: x1,
            max_z: z1,
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        if (cz | cx) < 0 || x1 < cx || z1 < cz {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let read = |t: &Rc<TrafficNetworkMap_TileInfo>| t.network_occupant();
        loop {
            if let Some(t) = net.safe_get_tile_info_at_cell(cx, cz) {
                let o = read(&t).expect("TileInfo +0x0 null (the original does not test it)");
                if o.is_of_type(NetworkManager_eNetworkType(0))
                    || o.is_of_type(NetworkManager_eNetworkType(3))
                    || o.is_of_type(NetworkManager_eNetworkType(6))
                {
                    *x = cx;
                    *z = cz;
                    return Some(o);
                }
            }
            it.get_next(&mut cx, &mut cz);
            if it.ring_counter > 7 {
                return None;
            }
        }
    }

    /// Adds a riot leader at (x, z) and returns whether a pedestrian was created.
    /// Finds the nearest road. If there is none, returns false. Also returns false if police power there, through the response curve, is above 1, or there are already `snRiotMaxLeaders` leaders.
    /// Otherwise creates a pedestrian of type `0x4107` at the cell corner plus 16 times a random offset on each axis, placed at the terrain altitude. With a pedestrian, records a leader on the road, sets its state, makes it visible, registers the disaster location with the forced flag, and marks network occupants.
    /// Always updates the phase.
    pub fn add_riot_leader(&self, x: i32, z: i32, forced: bool) -> bool {
        let (mut cx, mut cz) = (x, z);
        let Some(road) = self.find_nearest_road_tile(&mut cx, &mut cz) else { return false };
        let police = ctx().police_sim();
        let grid = police.get_police_power_grid().expect("GetPolicePowerGrid (not tested)");
        let power = grid.get_cell_value(cx, cz);
        let out = curve_output(&self.st.borrow().police_curve, i32::from(power).to_f32_lossy());
        if cvttss2si32(out) > 1 {
            return false;
        }
        if self.leaders.borrow().len() as u64 >= u64::from(RIOT_MAX_LEADERS.load(Ordering::Relaxed)) {
            return false;
        }
        let c = city();
        let peds = c.get_pedestrian_manager().expect("GetPedestrianManager (not tested)");
        let k = s3dlib_k_zero();
        let (mut px, mut pz) = (k, k);
        c.cell_corner_to_position(cx, cz, &mut px, &mut pz);
        let r = with_s_random(framework::random::Random::random_double_uniform);
        px = (r * 16.0 + f64::from(px)).to_f32_lossy();
        let r = with_s_random(framework::random::Random::random_double_uniform);
        pz = (r * 16.0 + f64::from(pz)).to_f32_lossy();
        let terrain = ctx().terrain();
        let py = terrain.get_altitude(px, pz);
        let pos = Vector3 { x: px, y: py, z: pz };
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let auto = peds.create_automaton(RIOT_LEADER_AUTOMATON_TYPE, &pos, 2, &key, None, 0xff, None);
        let made = auto.is_some();
        if let Some(a) = auto {
            self.leaders.borrow_mut().push(RiotLeader {
                automaton: Some(a.clone()),
                accum: 0,
                level: -1,
                max_level: -1,
                network: Some(road.clone()),
            });
            a.set_state(8, None, -1.0, true, 0, 0, None);
            a.set_visible(true);
            let layer = c.get_disaster_layer().expect("GetDisasterLayer (not tested)");
            let occ = a.as_occupant();
            let zoom = i32::from(self.st.borrow().location_zoom);
            layer.register_disaster_location(self.as_instance().as_ref(), 0, 0, occ.as_ref(), zoom, !forced);
            self.mark_riot_network_occupants(None, cx, cz);
        }
        drop(road);
        self.update_phase();
        made
    }

    /// Shuts down once. Unregisters the disaster locations, removes the instance from the ATM tickables and from the manager's list, and releases the manager reference. Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        let layer = city().get_disaster_layer().expect("GetDisasterLayer (not tested)");
        layer.unregister_disaster_locations(self.as_instance().as_ref());
        if let Some(atm) = crate::disaster_layer::sl_atm() {
            atm.remove_tickable_object(self.as_target().as_ref(), RIOT_TICK_PRIORITY);
        }
        self.manager().remove_instance_from_list_riot(self.as_instance().as_ref());
        let m = self.manager.borrow_mut().take();
        drop(m);
        true
    }

    /// Destructor: shuts down if initialised. The vectors, timer and leader list go with the struct, releasing each road.
    pub fn drop_d2(&self) {
        if self.st.borrow().initialized {
            self.shutdown_impl();
        }
        self.leaders.borrow_mut().clear();
    }

    /// Updates the riot visual effects. Removes the `Riot1` to `RiotN` effects, then adds `Riot<level + 1>` if the level is between 0 and N-1.
    pub fn update_riot_effects(&self, a: &dyn AutomatonInterface, level: i32) {
        let n = self.st.borrow().level_count;
        if n == 0 {
            return;
        }
        let mut i = 0u32;
        loop {
            i = i.wrapping_add(1);
            a.remove_reg_effect(&EngineString::from_str(&format!("Riot{}", i.cast_signed())));
            if i >= n {
                break;
            }
        }
        if level >= 0 && n > level.cast_unsigned() {
            let s = EngineString::from_str(&format!("Riot{}", level.wrapping_add(1)));
            a.add_reg_effect(&s, &s);
        }
    }

    /// Runs once per elapsed second. The next node is taken before the body runs, so leaders added during the last iteration wait for the next update.
    /// For each leader, adds the truncated value of (1 - police power at its cell, through the curve) to its accumulator. Its level is the accumulator divided by the threshold. A negative accumulator, or a leader not flagged active, gives level -1.
    /// On a new level, updates the riot effects. If the level is below the level count and above the highest so far, spawns the per-level leaders at its cell (forced) and adds the controller `riot_leader_<level>`.
    /// Level -1 or past the count: sets the state to 1, removes the controllers and location, releases the leader and erases it.
    /// Otherwise takes the cell of its position (floor of x/16 and z/16). A new road there is marked and kept.
    pub fn update(&self) {
        let now = self.timer.borrow().0.get_elapsed_time();
        if now < self.st.borrow().next_update {
            return;
        }
        self.st.borrow_mut().next_update = now.wrapping_add(1);
        let police = ctx().police_sim();
        let grid = police.get_police_power_grid().expect("GetPolicePowerGrid (not tested)");
        let mut i = 0usize;
        if self.leaders.borrow().is_empty() {
            self.update_phase();
            return;
        }
        loop {
            let has_next = i + 1 < self.leaders.borrow().len();
            let l = self.leaders.borrow()[i].clone();
            let a = l.automaton.clone().expect("tRiotLeader automaton null (the original does not test it)");
            let c = city();
            let mut p = [0.0f32; 3];
            a.as_occupant().expect("AsOccupant").get_position(&mut p);
            let (mut cx, mut cz) = (0i32, 0i32);
            c.position_to_cell(p[0], p[2], &mut cx, &mut cz);
            let power = grid.get_cell_value(cx, cz);
            let out = curve_output(&self.st.borrow().police_curve, i32::from(power).to_f32_lossy());
            let d = 1.0f32 - out;
            let accum = (cvttss2si32(d)).wrapping_add(l.accum);
            self.leaders.borrow_mut()[i].accum = accum;
            let th = self.st.borrow().level_threshold;
            let mut level = if accum < 0 { -1 } else { ((accum.cast_unsigned()) / th).cast_signed() };
            if !a.as_occupant().expect("AsOccupant").is_flag_set(1) {
                level = -1;
            }
            let mut done = level == -1;
            if level != l.level {
                let none = level == -1;
                self.leaders.borrow_mut()[i].level = level;
                self.update_riot_effects(&*a, level);
                let n = self.st.borrow().level_count;
                done = (level.cast_unsigned()) >= n || none;
                let max = self.leaders.borrow()[i].max_level;
                if (level.cast_unsigned()) < n && level > max {
                    self.leaders.borrow_mut()[i].max_level = level;
                    if (self.leaders.borrow().len() as u64) < u64::from(RIOT_MAX_LEADERS.load(Ordering::Relaxed)) {
                        let mut k = self.st.borrow().leaders_per_level[level.wrap::<usize>()].cast_signed();
                        if k > 0 {
                            let mut q = [0.0f32; 3];
                            a.as_occupant().expect("AsOccupant").get_position(&mut q);
                            let (mut lx, mut lz) = (0i32, 0i32);
                            c.position_to_cell(q[0], q[2], &mut lx, &mut lz);
                            loop {
                                self.add_riot_leader(lx, lz, true);
                                k -= 1;
                                if k <= 0 {
                                    break;
                                }
                            }
                        }
                    }
                    let name =
                        EngineString::from_str(&RIOT_LEADER_CONTROLLER_NAME_FORMAT.replace("%d", &level.to_string()));
                    let acm = c.get_automata_controller_manager().expect("GetAutomataControllerManager (not tested)");
                    acm.add_controller_from_template_name(a.as_occupant().as_ref(), &name, None);
                }
            }
            let mut removed = false;
            if done {
                a.set_state(1, None, -1.0, false, 0, 0, None);
                let acm = c.get_automata_controller_manager().expect("GetAutomataControllerManager (not tested)");
                acm.remove_controllers(a.as_occupant().as_ref());
                let layer = c.get_disaster_layer().expect("GetDisasterLayer (not tested)");
                layer.unregister_disaster_location_by_occupant(self.as_instance().as_ref(), a.as_occupant().as_ref());
                let gone = self.leaders.borrow_mut().remove(i);
                drop(gone);
                removed = true;
            } else {
                let k = s3dlib_k_zero();
                let mut q = [k, k, k];
                a.get_position(&mut q);
                let fx = q[0] * 0.0625f32;
                let tx = magic_floor(fx);
                let fz = q[2] * 0.0625f32;
                let tz = magic_floor(fz);
                let net = c.get_traffic_network().expect("GetTrafficNetwork (not tested)");
                if let Some(t) = net.safe_get_tile_info_at_cell(tx, tz) {
                    let read = |t: &Rc<TrafficNetworkMap_TileInfo>| t.network_occupant();
                    let cur = self.leaders.borrow()[i].network.clone();
                    if let Some(o) = read(&t)
                        && !same_net(Some(&o), cur.as_ref())
                    {
                        self.mark_riot_network_occupants(None, tx, tz);
                        let o2 = read(&t);
                        let cur = self.leaders.borrow()[i].network.clone();
                        if !same_net(o2.as_ref(), cur.as_ref()) {
                            self.leaders.borrow_mut()[i].network = o2;
                        }
                    }
                }
            }
            if !has_next {
                break;
            }
            if !removed {
                i += 1;
            }
        }
        self.update_phase();
    }

    /// Serialises the instance. Writes version 2 as a u16, then the phase, timer, the value at 0x78, and the leader count. For each leader writes its automaton's occupant, accumulator, level, max level (s32) and road.
    /// Returns true unless the stream reports an error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(RIOT_STREAM_VERSION);
        s.set_uint32(self.st.borrow().phase.cast_unsigned());
        write_rz_timer(s, &*self.timer.borrow());
        s.set_uint32(self.st.borrow().next_update);
        let leaders = self.leaders.borrow().clone();
        s.set_uint32(leaders.len().trunc::<u32>());
        let unk = s;
        for l in &leaders {
            let a = l.automaton.as_ref().expect("tRiotLeader automaton null (not tested)");
            let occ = a.as_occupant();
            write_serializable_rc(unk, occ.as_ref());
            s.set_sint32(l.accum);
            s.set_sint32(l.level);
            s.set_sint32(l.max_level);
            write_serializable_rc(unk, l.network.as_ref());
        }
        !s.get_error()
    }

    /// Deserialises the instance. Requires version 2, otherwise returns false.
    /// Reads the phase, timer, the value at 0x78 and the count. The leader list is resized to the count with zeroed leaders, then each leader read is appended after them, so the placeholder leaders remain at the front.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_state_checked(s).is_ok()
    }

    /// Checked form of [`Self::read_impl`]: the same bytes in the same order, but a value the stream
    /// cannot supply, a wrong version, an oversized leader count or a stream left in error is reported
    /// as a [`LoadError`].
    pub fn read_state_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut ver = 0u16;
        if !s.get_uint16(&mut ver) {
            return Err(LoadError::StreamError);
        }
        if ver != RIOT_STREAM_VERSION {
            return Err(LoadError::UnsupportedVersion {
                expected: u32::from(RIOT_STREAM_VERSION),
                got: u32::from(ver),
            });
        }
        let phase = read_u32_checked(s)?;
        let mut timer = RiotTimer(Timer::new(timer_units::MILLISECONDS));
        read_rz_timer(s, &mut timer);
        let next_update = read_u32_checked(s)?;
        let n = read_u32_checked(s)?;
        // A leader count beyond any real riot is a corrupt save: stop before allocating it.
        if n > MAX_SAVED_RIOT_LEADERS {
            return Err(LoadError::CountExceedsLimit { count: n, max: MAX_SAVED_RIOT_LEADERS });
        }
        {
            let mut st = self.st.borrow_mut();
            st.phase = phase.cast_signed();
            st.next_update = next_update;
            *self.timer.borrow_mut() = timer;
        }
        self.leaders.borrow_mut().resize(n as usize, RiotLeader::default());
        let unk = s;
        for _ in 0..n {
            let mut l = RiotLeader::default();
            let a: Option<Rc<dyn AutomatonInterface>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            l.automaton = a;
            s.get_sint32(&mut l.accum);
            s.get_sint32(&mut l.level);
            s.get_sint32(&mut l.max_level);
            let o: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            l.network = o;
            self.leaders.borrow_mut().push(l);
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

fn same_net(a: Option<&Rc<dyn NetworkOccupantInterface>>, b: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>(),
        (None, None) => true,
        _ => false,
    }
}

/// Zero constant (0.0). This file's copy is filled in by static initialisation.
fn s3dlib_k_zero() -> f32 {
    0.0
}

impl Object for DisasterInstanceRiot {
    // interface answers interface IDs `0xe4fda3d4` and `0x22223ba4` with their interface pointers, and defers other IDs to the base unknown.
    // Release is the base's. Reference counting is handled by the base: when the count falls below 2, the destructor runs Shutdown if initialised.
    // Counted.
    framework::interfaces! { DisasterInstanceRiot [ref_count => DisasterInstanceRiot::drop_d2] {
        dyn Serializable,
        dyn DisasterInstance,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstanceRiot {
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the stored manager reference as an `DisasterManagerInterface`.
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone().map(|m| m as Rc<dyn DisasterManagerInterface>)
    }
    fn get_id(&self) -> i32 {
        RIOT_DISASTER_ID.cast_signed()
    }
    /// Always returns false. No location is provided.
    fn get_location(&self, _a0: &mut i32, _a1: &mut i32) -> bool {
        false
    }
    /// Returns the current phase.
    fn get_phase(&self) -> i32 {
        self.st.borrow().phase
    }
}

impl Serializable for DisasterInstanceRiot {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        return CLSID_DISASTER_INSTANCE_RIOT
    }
}

impl MessageTarget2Interface for DisasterInstanceRiot {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Handles messages. The tick message runs Update. Returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        // The periodic tick message that drives Update.
        match_msg!(msg {
            msg::AnimationTick(_) => self.update(),
            _ => {}
        });
        true
    }
}

/// The riot disaster manager: the base `DisasterManager` and the set of riot occupants.
pub struct DisasterManagerRiot {
    /// Self handle: `as_isc4_disaster_manager` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The base disaster manager (`DisasterManager`).
    pub base: DisasterManager,
    /// A set of `NetworkOccupantInterface` pointers, ordered by address (each has a reference taken).
    pub riot_occupants: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
}

fn addr(o: &Rc<dyn NetworkOccupantInterface>) -> usize {
    Rc::as_ptr(o).cast::<u8>() as usize
}

impl DisasterManagerRiot {
    /// The inline constructor (`DisasterManager()` and the empty set).
    pub fn new() -> Rc<Self> {
        let m = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base: DisasterManager::new(),
            riot_occupants: RefCell::new(Vec::new()),
        });
        THREAD_STATE.with(|tls| tls.riot_managers.publish(&m));
        m
    }

    /// The riot manager behind an interface handle, read from this crate's typed slot. None when the handle is not a riot manager this crate created.
    pub fn concrete_of(m: &Rc<dyn DisasterManagerInterface>) -> Option<Rc<Self>> {
        THREAD_STATE.with(|tls| tls.riot_managers.get(m))
    }

    /// Frees the set's entries and drops the base manager. Each occupant reference is dropped with its Rc, which Rust manages for memory.
    pub fn drop_d2(&self) {
        let s = std::mem::take(&mut *self.riot_occupants.borrow_mut());
        drop(s);
        self.base.drop_d2();
    }

    /// Returns this manager's `DisasterManagerInterface` face.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Always returns false; no riot is started by this overload.
    pub fn attempt_disaster_start_impl(&self) -> bool {
        false
    }

    /// Starts a riot at (x, z) only while the active instance count is below the riot instance limit.
    /// When there is room, a new instance is created, given an extra reference, added to the instance list, initialised, given a riot leader at (x, z) with no flag, and then released.
    /// Returns false.
    pub fn attempt_disaster_start_at_impl(&self, x: i32, z: i32) -> bool {
        if self.base.get_active_instance_count().cast_unsigned() >= RIOT_MAX_INSTANCES.load(Ordering::Relaxed) {
            return false;
        }
        let inst = DisasterInstanceRiot::new();
        framework::refcount::add_ref(&*inst); // Takes an extra reference to the instance.
        self.base.add_instance_to_list(Some(&(inst.clone() as Rc<dyn DisasterInstance>)));
        inst.init();
        inst.add_riot_leader(x, z, false);
        framework::refcount::release(&*inst); // Drops the extra reference taken above.
        false
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_DISASTER_MANAGER_RIOT
    }

    /// Reads the riot instance limit and the riot leader limit from the riot tuning key.
    pub fn read_tuning_parameters() -> bool {
        let Some(ex) = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &RIOT_TUNING_KEY) else { return false };
        let h = ex.as_isc_property_holder().expect("ReadTuningParameters: null property holder");
        let mut v = RIOT_MAX_INSTANCES.load(Ordering::Relaxed);
        prop_u32(&*h, PROP_RIOT_MAX_INSTANCES, &mut v);
        RIOT_MAX_INSTANCES.store(v, Ordering::Relaxed);
        let mut v = RIOT_MAX_LEADERS.load(Ordering::Relaxed);
        prop_u32(&*h, PROP_RIOT_MAX_LEADERS, &mut v);
        RIOT_MAX_LEADERS.store(v, Ordering::Relaxed);
        drop(ex);
        true
    }

    /// Runs the base manager's initialisation, then reads the riot tuning parameters if that succeeded.
    pub fn init_impl(&self) -> bool {
        let ok = self.base.init();
        if ok {
            Self::read_tuning_parameters();
        }
        ok
    }

    /// Clears the riot network occupants: each occupant is visited in address order, has its removal flags set (value 2), and is released.
    /// Afterwards the set is emptied.
    pub fn clear_riot_network_occupants(&self) {
        let all = self.riot_occupants.borrow().clone();
        for o in &all {
            let occ = o.as_occupant().expect("AsOccupant (not tested)");
            occ.set_removal_flags(2);
        }
        drop(all);
        self.riot_occupants.borrow_mut().clear();
    }

    /// Clears the riot network occupants if the manager was initialised, then runs the base manager's shutdown.
    pub fn shutdown_impl(&self) -> bool {
        if self.base.is_initialized() {
            self.clear_riot_network_occupants();
        }
        self.base.shutdown()
    }

    /// Adds an occupant to the riot set. Null or already-present occupants are ignored.
    /// Otherwise takes a reference, clears the removal flags (value 2), then inserts it.
    pub fn add_riot_network_occupant(&self, o: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(o) = o else { return };
        let key = addr(o);
        if self.riot_occupants.borrow().binary_search_by(|e| addr(e).cmp(&key)).is_ok() {
            return;
        }
        let occ = o.as_occupant().expect("AsOccupant (not tested)");
        occ.unset_removal_flags(2);
        let Err(pos) = self.riot_occupants.borrow().binary_search_by(|e| addr(e).cmp(&key)) else { return };
        self.riot_occupants.borrow_mut().insert(pos, o.clone());
    }

    /// Removes the instance via the base manager, then clears the riot network occupants once no instances remain.
    pub fn remove_instance_from_list_riot(&self, inst: Option<&Rc<dyn DisasterInstance>>) -> bool {
        let r = self.base.remove_instance_from_list(inst);
        if self.base.instances.borrow().is_empty() {
            self.clear_riot_network_occupants();
        }
        r
    }

    /// Inherited from the base manager unchanged; adds an instance to the list.
    pub fn add_instance_to_list_concrete(&self, inst: Option<&Rc<dyn DisasterInstance>>) {
        self.base.add_instance_to_list(inst);
    }

    /// Always returns true.
    pub fn on_standard_message(&self, _msg: &MessageRef) -> bool {
        true
    }
}

/// Concrete face the riot instance's Init uses to reach this manager, keyed by the class CLSID.
/// This face is not answered by the base manager's query interface.
impl framework::object::InterfaceId for DisasterManagerRiot {
    const IID: u32 = CLSID_DISASTER_MANAGER_RIOT;
}
framework::role_slot!(DisasterManagerRiot);

impl Object for DisasterManagerRiot {
    // Query interface answers the message target 2, `DisasterManagerInterface`, `Object`, and the concrete face above.
    // `AddRef` and `Release` use the default `Object` behaviour, which has no side effects.
    framework::interfaces! { DisasterManagerRiot {
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
        struct DisasterManagerRiot,
    } }
}

impl DisasterManagerInterface for DisasterManagerRiot {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn get_id(&self) -> i32 {
        RIOT_DISASTER_ID.cast_signed()
    }
    fn attempt_disaster_start(&self) -> bool {
        self.attempt_disaster_start_impl()
    }
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        self.attempt_disaster_start_at_impl(x, z)
    }
    fn add_instance_to_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>) {
        self.base.add_instance_to_list(disaster_instance);
    }
    fn remove_instance_from_list(&self, inst: Option<&Rc<dyn DisasterInstance>>) -> bool {
        self.remove_instance_from_list_riot(inst)
    }
    framework::delegate! { to self.base;
        /// Inherited from the base manager; returns the number of active instances.
        fn get_active_instance_count(&self) -> i32;
        /// Inherited from the base manager; returns the current instances.
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl MessageTarget2Interface for DisasterManagerRiot {
    /// Inherited from the base manager; standard messages are routed to the riot's standard-message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_tuning_parameters;

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_static_seed;

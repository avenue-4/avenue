use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};

use ::av_lib::spiral_iterator::SpiralIterator;
use av_api::msg::{self, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::sl;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
#[cfg(test)]
use framework::object::RoleLookup as _;
use framework::random::Random;

use crate::disaster_layer::DisasterManager;
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use ::av_lib::occupant_filter::OccupantFilter;

/// Salt `XORed` into the seed of the pipe-burst random generator.
pub const PIPE_BURST_RANDOM_SALT: u32 = 0xec09_c1d1;

/// Random generator for pipe bursts, seeded the same way as the earthquake's ([`crate::disaster_earthquake::EARTHQUAKE_RAND_GEN`]) but with its own salt.
/// Seeded on first use or in [`global_init`], not at load time.
pub static PIPE_BURST_RAND_GEN: LazyLock<Mutex<Random>> =
    LazyLock::new(|| Mutex::new(Random::new(static_random_seed(local_now(), PIPE_BURST_RANDOM_SALT))));

/// Startup initializer: sets up this module's constants, then seeds the random generator.
pub fn global_init() {
    LazyLock::force(&PIPE_BURST_RAND_GEN);
}

/// Occupant type accepted by the inclusion filter.
pub const PIPE_OCCUPANT_TYPE: u32 = 0xc772_bf98;

/// Watered pipe filter: an `OccupantFilter` plus the plumbing simulator in `plumbing`.
pub struct WateredPipeFilter {
    /// The occupant filter, including its reference count.
    pub base: OccupantFilter,
    /// The city's plumbing simulator, with a reference added. Set by the pipe burst disaster
    /// instance.
    pub plumbing: RefCell<Option<Rc<dyn PlumbingSimulatorInterface>>>,
}

impl WateredPipeFilter {
    /// Constructor: initializes the base occupant filter and its vtables, and leaves the cached watered-pipe reference empty.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new(), plumbing: RefCell::new(None) })
    }

    /// Drop: releases the cached occupant reference if one is set, clears it, then drops the base occupant filter.
    pub fn drop_d2(&self) {
        let p = self.plumbing.borrow_mut().take();
        drop(p);
    }
}

impl Object for WateredPipeFilter {
    // Interfaces are inherited from the base occupant filter: serializable, unknown, and the occupant filter interface, listed in the base class's order.
    // Release only runs the deleting destructor below a count of 2 (the `Drop`); otherwise the Object defaults apply.
    framework::interfaces! { WateredPipeFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl Serializable for WateredPipeFilter {
    framework::delegate! { to self.base;
        /// Writes the filter's state to the stream; inherited from the base occupant filter.
        fn write(&self, stream: &dyn OStream) -> bool;
        /// Reads the filter's state from the stream; inherited from the base occupant filter.
        fn read(&self, stream: &dyn IStream) -> bool;
        /// Returns the class ID `0xa9c74dc9`, inherited from the base occupant filter.
        fn get_gzclsid(&self) -> u32;
    }
}

impl OccupantFilterInterface for WateredPipeFilter {
    /// Accepts only occupants of type `0xc772bf98`. For those, it queries the network-occupant interface, takes the occupant's occupied cell, and asks the plumbing simulator whether that cell is watered, then releases the interface.
    /// Callers test the returned boolean.
    /// Without a plumbing simulator this panics.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("cSC4WateredPipeFilter::IsOccupantIncluded: null occupant");
        if occ.get_type() != PIPE_OCCUPANT_TYPE {
            return false;
        }
        let Some(net) = occ.as_pipe_occupant() else {
            return false;
        };
        let (mut x, mut z) = (0u32, 0u32);
        net.get_occupied_cell(&mut x, &mut z);
        let plumbing = self.plumbing.borrow().clone().expect("cSC4WateredPipeFilter: null +0x18");
        let watered = plumbing.is_cell_watered(x.cast_signed(), z.cast_signed());
        drop(net);
        watered
    }
    framework::delegate! { to self.base;
        /// Checks whether a type is included; inherited from the base occupant filter.
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// Checks whether a property holder is included; inherited from the base occupant filter.
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

// ---------------------------------------------------------------------------------------------
// DisasterInstancePipeBurst / DisasterManagerPipeBurst (sheet R-O0-03)
// ---------------------------------------------------------------------------------------------

/// Disaster ID reported by both the instance and the manager.
pub const PIPE_BURST_DISASTER_ID: u32 = 0x4a13_32e8;
/// Class ID of the pipe-burst disaster manager.
pub const DISASTER_MANAGER_PIPE_BURST_CLSID: u32 = 0x4a13_2fdf;
/// Messages the instance subscribes to on init and unsubscribes from on shutdown, in this order.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::ViewLevel, msg::OccupantInserted, msg::OccupantRemoved];
/// Property an inserted occupant must not have for `DoOccupantInserted` (`DoMessage`, `0x29244db`).
pub const PROP_SKIP_OCCUPANT_INSERTED: u32 = 0x0292_44db;
/// Priority of the instance in the AnimationTickManagerInterface (`movl $0xc0`).
pub const TICK_PRIORITY: u32 = 0xc0;
/// Resource key of the pipe-burst tuning exemplar (instance 3).
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x29b6_c670, instance_id: 3 };
/// IID `GetResource` asks for (`movl $0xa52160f5`).
pub const IID_TUNING_EXEMPLAR: u32 = 0xa521_60f5;
pub const PROP_MIN_LEAK_TIME: u32 = 0x4a08_c600;
pub const PROP_MAX_LEAK_TIME: u32 = 0x4a08_c601;
pub const PROP_GO_TO_ZOOM_LEVEL: u32 = 0xca82_1b8c;
/// The network type `ConnectsToNeighbor` is asked for in `BurstPipe` (`4`).
pub const PIPE_NETWORK_TYPE: u32 = 4;
/// Default minimum leak time before a burst, in microseconds; replaced by the tuning parameters when they are read.
pub static K_MIN_LEAK_TIME_BEFORE_BURST: AtomicI32 = AtomicI32::new(5_000_000);
/// Default maximum leak time before a burst, in microseconds; replaced by the tuning parameters when they are read.
pub static K_MAX_LEAK_TIME_BEFORE_BURST: AtomicI32 = AtomicI32::new(10_000_000);
/// Zoom level the camera moves to for a disaster; zero until the tuning parameters are read.
pub static K_GO_TO_ZOOM_LEVEL: AtomicU8 = AtomicU8::new(0);
/// Whether static initialization has run; cleared at static shutdown.
pub static INITED: AtomicBool = AtomicBool::new(false);
/// Per-neighbour X offsets, indexed 0 to 3, used when bursting a pipe.
pub const K_OFFSET_X: [i32; 4] = [-1, 0, 1, 0];
pub const K_OFFSET_Z: [i32; 4] = [0, -1, 0, 1];

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The removed occupant carried by the message. In this port it travels in the `Object` slot
/// (the catalog's `OccupantRemoved` carries no payload yet; the transitional reader takes either
/// form) and is asked for `OccupantInterface`.
fn msg_occupant(msg: &framework::message2::MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

use framework::x86::cvttss2si64;

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u8;
use framework::cast::*;

/// A pipe occupant: the network occupant the interface lookup gives (`net`), and its
/// occupant interface, the same object (the cast is free in the original).
#[derive(Clone)]
pub struct PipeRef {
    pub net: Rc<dyn NetworkOccupantInterface>,
    pub occ: Rc<dyn OccupantInterface>,
}

/// A leaking pipe, stored as the payload of a list node.
#[derive(Default, Clone)]
pub struct LeakyPipe {
    /// A three-component vector, first zero, then set from the pipe's position.
    pub position: [f32; 3],
    /// The cell.
    pub x: i32,
    pub z: i32,
    /// Time leaked so far (`DoAnimationTick` adds the tick).
    pub elapsed: u32,
    /// Time before the burst, drawn at random in [kMin, kMax].
    pub burst_time: i32,
    /// The leak effect.
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
}

/// Leaks waiting to start: a tick counter and the neighbouring cells, stored as points with x in `x` and z in `y`.
#[derive(Debug, Default, Clone)]
pub struct LeaksInWait {
    pub ticks: i32,
    pub cells: Vec<GridPoint<i32>>,
}

/// DisasterInstancePipeBurst (sizeof 0x88). The two `std::lists` are `Vec`s in list order.
pub struct DisasterInstancePipeBurst {
    /// Self handle: `as_isc4_disaster_instance`, `as_target`, `shutdown`, `do_animation_tick`, `do_message_impl` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The reference count: its last release runs the destructor (Shutdown when started).
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data state (flags, view level, cell counts, waiting leaks).
    pub(crate) st: RefCell<PipeBurstState>,
    /// The pipe burst manager, with a reference added. Getting its manager gives an
    /// `DisasterManagerInterface`.
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// The city's terrain, with a reference added.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The city's effects manager, with a reference added.
    pub effects: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The instance's watered pipe filter.
    pub filter: RefCell<Option<Rc<WateredPipeFilter>>>,
    /// A list of leaky pipes (`LeakyPipe`); each holds its leak effect handle.
    pub leaky_pipes: RefCell<Vec<LeakyPipe>>,
}

/// Plain-data state of [`DisasterInstancePipeBurst`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Debug, Default)]
pub struct PipeBurstState {
    /// Set by `init`, cleared by `shutdown`.
    pub started: bool,
    /// The view level (the first integer of the view level information).
    pub view_level: i32,
    /// The city's cell count along x and along z.
    pub cells_x: i32,
    pub cells_z: i32,
    /// A list of `LeaksInWait` entries.
    pub leaks_in_wait: Vec<LeaksInWait>,
}

impl DisasterInstancePipeBurst {
    /// Creates a new instance with its base classes set up, its state zeroed and both lists empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(PipeBurstState::default()),
            manager: RefCell::new(None),
            terrain: RefCell::new(None),
            effects: RefCell::new(None),
            filter: RefCell::new(None),
            leaky_pipes: RefCell::new(Vec::new()),
        })
    }

    /// Returns this object as the disaster-instance interface.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Always reports zero damaged occupants.
    pub fn get_damaged_occupants_count(&self) -> i32 {
        0
    }

    /// Loads the tuning parameters from the exemplar resource found by [`TUNING_KEY`]: its property holder, the minimum and maximum leak times (seconds converted to microseconds and truncated to 32 bits), and the zoom level. Then releases the resource.
    /// Assumes the resource manager is present; there is no null check.
    /// If the first leak-time property is missing its value is 0.0; if the second is missing it reuses the first.
    /// Returns false when the resource lookup fails; callers ignore the result.
    pub fn read_tuning_parameters() -> bool {
        let Some(ex) = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &TUNING_KEY) else { return false };
        let h = ex.as_isc_property_holder().expect("ReadTuningParameters: null property holder");
        let mut f = 0.0f32;
        prop_f32(&*h, PROP_MIN_LEAK_TIME, &mut f);
        K_MIN_LEAK_TIME_BEFORE_BURST.store(cvttss2si64(f * 1_000_000.0f32).trunc::<i32>(), Ordering::Relaxed);
        prop_f32(&*h, PROP_MAX_LEAK_TIME, &mut f);
        K_MAX_LEAK_TIME_BEFORE_BURST.store(cvttss2si64(1_000_000.0f32 * f).trunc::<i32>(), Ordering::Relaxed);
        let mut z = K_GO_TO_ZOOM_LEVEL.load(Ordering::Relaxed);
        prop_u8(&*h, PROP_GO_TO_ZOOM_LEVEL, &mut z);
        K_GO_TO_ZOOM_LEVEL.store(z, Ordering::Relaxed);
        drop(ex);
        true
    }

    /// Static shutdown hook: clears the static-initialized flag and returns true.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        INITED.store(false, Ordering::Relaxed);
        true
    }

    /// Runs once: registers the static shutdown callback and reads the tuning parameters.
    pub fn static_init() -> bool {
        if INITED.load(Ordering::Relaxed) {
            return true;
        }
        INITED.store(true, Ordering::Relaxed);
        let app = ctx().sc4();
        app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        Self::read_tuning_parameters();
        true
    }

    /// Creates a visual effect by name and places it at the given position with an identity rotation, then starts it.
    /// Output is set to null first. Without `keep`, the effect is released and the output cleared.
    pub fn create_particle_effect(
        &self,
        name: &str,
        pos: &[f32; 3],
        keep: bool,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) {
        *out = None;
        let fx = self.effects.borrow().clone().expect("CreateParticleEffect: null effects manager (+0x38)");
        if !fx.create_visual_effect_by_name(name, out) {
            return;
        }
        let e = out.clone().expect("CreateParticleEffect: CreateVisualEffect returned true without an effect");
        let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
        let t = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
            trans_scale: [pos[0], pos[1], pos[2], 1.0],
        };
        e.set_source_transform(&t);
        e.start(VisualEffectTransitionType(0));
        if keep {
            return;
        }
        drop(e);
        *out = None;
    }

    /// Posts a message with the three values as its data fields, if the message service is available; otherwise does nothing.
    pub fn post_message<M: av_api::msg::MessageId<Data = M>>(m: &M) {
        let Some(ms2) = sl_ms2() else { return };
        ms2.post(m, false);
    }

    /// Replaces any existing leak effect on the pipe: stops and releases the old one, then creates a new one.
    /// Uses the above-ground effect at view level 1 and the underground effect at view level 3, and remembers the chosen name.
    /// Resets the elapsed time to 0 and picks a random burst time between the minimum and maximum leak times.
    /// Posts the burst message for the pipe's cell.
    pub fn create_leak_effect_for_pipe(&self, p: &mut LeakyPipe) {
        if let Some(e) = p.effect.take() {
            e.stop(VisualEffectTransitionType(1));
            drop(e);
        }
        let view_level = self.st.borrow().view_level;
        match view_level {
            1 => self.create_particle_effect("burst_pipe_aboveground", &p.position, true, &mut p.effect),
            3 => self.create_particle_effect("burst_pipe_underground", &p.position, true, &mut p.effect),
            _ => {}
        }
        p.elapsed = 0;
        let (lo, hi) = (
            K_MIN_LEAK_TIME_BEFORE_BURST.load(Ordering::Relaxed),
            K_MAX_LEAK_TIME_BEFORE_BURST.load(Ordering::Relaxed),
        );
        p.burst_time = PIPE_BURST_RAND_GEN.lock().unwrap().random_sint32_range_uniform(lo, hi);
        Self::post_message(&msg::PipeBurst { x: p.x, z: p.z, data3: 0 });
    }

    /// Runs `CreateLeakEffectForPipe` on the node at `i` (taken out of the list for the call).
    fn create_leak_effect_at(&self, i: usize) {
        let mut p = std::mem::take(&mut self.leaky_pipes.borrow_mut()[i]);
        self.create_leak_effect_for_pipe(&mut p);
        self.leaky_pipes.borrow_mut()[i] = p;
    }

    /// Returns false if a leak already exists at the pipe's occupied cell.
    /// Otherwise adds a new leak entry at the back with a zero position, fills its position from the pipe, records the cell, and creates the leak effect. Returns true.
    pub fn start_leak_at_pipe(&self, pipe: &PipeRef) -> bool {
        let (mut x, mut z) = (0u32, 0u32);
        pipe.net.get_occupied_cell(&mut x, &mut z);
        let (x, z) = (x.cast_signed(), z.cast_signed());
        if self.leaky_pipes.borrow().iter().any(|p| p.x == x && p.z == z) {
            return false;
        }
        let i = {
            let mut l = self.leaky_pipes.borrow_mut();
            l.push(LeakyPipe::default());
            l.len() - 1
        };
        let mut pos = [0.0f32; 3];
        pipe.occ.get_position(&mut pos);
        {
            let mut l = self.leaky_pipes.borrow_mut();
            let n = &mut l[i];
            n.position = pos;
            n.x = x;
            n.z = z;
            n.effect = None;
        }
        self.create_leak_effect_at(i);
        true
    }

    /// Initializes the instance for a pipe: runs static init if needed, marks itself initialized, and stores the city size.
    /// Creates a watered-pipe filter using the plumbing simulator, takes references to the disaster manager, terrain and effects manager, and registers the instance in the instance list.
    /// Subscribes to the pipe-burst messages, adds itself as a tickable object with the value `0xc0`, and sets the view level (1 when there is no 3D view).
    /// If starting the leak at the pipe fails, shuts down and returns false.
    /// Otherwise registers the disaster location at the pipe's occupant with the go-to zoom level, announces that the disaster has begun, and returns true.
    pub fn init(&self, pipe: &PipeRef) -> bool {
        if !INITED.load(Ordering::Relaxed) {
            Self::static_init();
        }
        self.st.borrow_mut().started = true;
        let city = ctx().city();
        self.st.borrow_mut().cells_x = city.cell_count_x();
        self.st.borrow_mut().cells_z = city.cell_count_z();
        let filter = WateredPipeFilter::new();
        *self.filter.borrow_mut() = Some(filter.clone());
        *filter.plumbing.borrow_mut() = city.get_plumbing_simulator();
        let layer = city.get_disaster_layer().expect("cSC4DisasterInstancePipeBurst::Init: no disaster layer");
        if let Some(m) = layer.get_disaster_manager(PIPE_BURST_DISASTER_ID) {
            *self.manager.borrow_mut() = Some(m);
        }
        let me = self.as_disaster_instance();
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstancePipeBurst::Init: null manager (+0x28)");
        mgr.add_instance_to_list(me.as_ref());
        *self.terrain.borrow_mut() = city.get_terrain();
        *self.effects.borrow_mut() = city.get_effects_manager();
        let t = self.as_target();
        if let (Some(ms2), Some(t)) = (sl_ms2(), t.as_ref()) {
            SUBSCRIPTIONS.add(&*ms2, t);
        }
        if let Some(atm) = crate::disaster_layer::sl_atm() {
            atm.add_tickable_object(t.as_ref(), TICK_PRIORITY);
        }
        self.st.borrow_mut().view_level = ctx().try_view3d().map_or(1, |v| v.get_current_view_level());
        if !self.start_leak_at_pipe(pipe) {
            self.shutdown();
            return false;
        }
        let zoom = i32::from(K_GO_TO_ZOOM_LEVEL.load(Ordering::Relaxed));
        layer.register_disaster_location(me.as_ref(), 0, 0, Some(&pipe.occ), zoom, true);
        layer.disaster_has_begun(me.as_ref());
        true
    }

    /// Finds the pipe occupant at the given city cell via the occupant manager's first occupant lookup, then converts it to the pipe interface and releases the base occupant.
    /// Returns None if the conversion fails.
    pub fn get_pipe_at_location(&self, x: i32, z: i32) -> Option<PipeRef> {
        let om = ctx().occupant_manager();
        let filter = self.filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut occ = None;
        if !om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, filter.as_ref()) {
            return None;
        }
        let occ = occ.expect("GetFirstOccupantByStandardCityCell: true without an occupant");
        let net = occ.as_pipe_occupant()?;
        Some(PipeRef { net, occ })
    }

    /// Creates a sink hole at the cell: its position is the cell times the terrain's cell width, with zero size, scale 1.0, flags 3, and a value of 100.0.
    /// Applies the brush of kind 0x14 with these parameters.
    pub fn create_sink_hole(&self, x: i32, z: i32) {
        let t = self.terrain.borrow().clone().expect("CreateSinkHole: null terrain (+0x30)");
        let cw = t.cell_width();
        let fx = x.to_f32_lossy() * cw;
        let fz = z.to_f32_lossy() * cw;
        let mut p = TerrainBrushParameters {
            start_x: fx,
            start_z: fz,
            x: fx,
            z: fz,
            size: 0,
            amount: 1,
            scale_a: 1.0,
            scale_b: 1.0,
            redisplay_flags: 3,
            altitude: 100.0,
            ..Default::default()
        };
        t.apply_brush(0x14, &mut p);
    }

    /// Bursts the pipe at the given cell, if there is one; otherwise does nothing.
    /// Plays the `pipe_explodes` effect at the pipe's position.
    /// For each of the four neighbours the pipe connects to inside the city, queues a waiting leak with zero ticks if the neighbour list is not empty.
    /// If the demolition service is present, demolishes the pipe and posts the burst message.
    /// Releases the pipe, then creates the sink hole.
    pub fn burst_pipe(&self, x: i32, z: i32) {
        let Some(pipe) = self.get_pipe_at_location(x, z) else { return };
        let mut pos = [0.0f32; 3];
        pipe.occ.get_position(&mut pos);
        let mut tmp = None;
        self.create_particle_effect("pipe_explodes", &pos, false, &mut tmp);
        let mut cells: Vec<GridPoint<i32>> = Vec::new();
        for d in 0..4usize {
            if !pipe.net.connects_to_neighbor(d.trunc::<i32>(), NetworkManager_eNetworkType(PIPE_NETWORK_TYPE)) {
                continue;
            }
            let nz = K_OFFSET_Z[d].wrapping_add(z);
            let nx = K_OFFSET_X[d].wrapping_add(x);
            if nx >= 0 && nz >= 0 && self.st.borrow().cells_x > nx && self.st.borrow().cells_z > nz {
                cells.push(GridPoint { x: nx, y: nz });
            }
        }
        if !cells.is_empty() {
            self.st.borrow_mut().leaks_in_wait.push(LeaksInWait { ticks: 0, cells: cells.clone() });
        }
        if let Some(demo) = ctx().try_demolition() {
            demo.demolish_occupant(true, Some(&pipe.occ), Demolition_PrivilegeType(0), 0x302, None, false, None);
            Self::post_message(&msg::PipeBurst { x, z, data3: 0 });
        }
        drop(pipe);
        self.create_sink_hole(x, z);
    }

    /// Returns true at once if the disaster never started. Otherwise clears the started flag, stops and releases every leak effect and empties the leak list, unregisters this as an ATM tickable and removes its three message notifications, releases the effects manager, terrain and filter (plumbing first), then removes this from the manager's list without a null check and releases the manager. Waiting leaks are kept.
    pub fn shutdown(&self) -> bool {
        let _keep = self.me.upgrade();
        if !self.st.borrow().started {
            return true;
        }
        self.st.borrow_mut().started = false;
        let n = self.leaky_pipes.borrow().len();
        for i in 0..n {
            let e = self.leaky_pipes.borrow_mut().get_mut(i).and_then(|p| p.effect.take());
            if let Some(e) = e {
                e.stop(VisualEffectTransitionType(1));
            }
        }
        let old = std::mem::take(&mut *self.leaky_pipes.borrow_mut());
        drop(old);
        let t = self.as_target();
        if let Some(atm) = crate::disaster_layer::sl_atm() {
            atm.remove_tickable_object(t.as_ref(), TICK_PRIORITY);
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), t.as_ref()) {
            SUBSCRIPTIONS.remove(&*ms2, t);
        }
        *self.effects.borrow_mut() = None;
        *self.terrain.borrow_mut() = None;
        let f = self.filter.borrow_mut().take();
        if let Some(f) = f {
            *f.plumbing.borrow_mut() = None;
        }
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstancePipeBurst::Shutdown: null manager (+0x28)");
        mgr.remove_instance_from_list(self.as_disaster_instance().as_ref());
        *self.manager.borrow_mut() = None;
        true
    }

    /// Shuts down if started, then clears the waiting-leak list first and the active leak list second.
    pub fn drop_d2(&self) {
        if self.st.borrow().started {
            self.shutdown();
        }
        let a = std::mem::take(&mut self.st.borrow_mut().leaks_in_wait);
        drop(a);
        let b = std::mem::take(&mut *self.leaky_pipes.borrow_mut());
        drop(b);
    }

    /// Starts a leak at the pipe on each given cell, releasing the pipe reference afterwards.
    pub fn start_leak_at_cells(&self, cells: &[GridPoint<i32>]) {
        for c in cells {
            if let Some(p) = self.get_pipe_at_location(c.x, c.y) {
                self.start_leak_at_pipe(&p);
            }
        }
    }

    /// Advances the counter of each waiting entry by one. Entries whose counter was already at least 3 start their leaks and are removed from the wait list.
    pub fn tick_leaks_in_wait(&self) {
        let mut i = 0;
        while i < self.st.borrow().leaks_in_wait.len() {
            let v = {
                let mut st = self.st.borrow_mut();
                let w = &mut st.leaks_in_wait[i];
                let v = w.ticks;
                w.ticks = v.wrapping_add(1);
                v
            };
            if v >= 3 {
                let cells = self.st.borrow().leaks_in_wait[i].cells.clone();
                self.start_leak_at_cells(&cells);
                self.st.borrow_mut().leaks_in_wait.remove(i);
                continue;
            }
            i += 1;
        }
    }

    /// Ticks the waiting leaks first. Each active leak adds the elapsed time; once a leak with an effect has reached its burst time (compared as unsigned), the pipe bursts at its position, the effect is stopped but not released, and the leak is removed. When both lists are empty, unregisters the disaster locations from the layer, marks the disaster as ended, and shuts down.
    pub fn do_animation_tick(&self, dt: u32) {
        let _keep = self.me.upgrade();
        self.tick_leaks_in_wait();
        let mut i = 0;
        while i < self.leaky_pipes.borrow().len() {
            let (burst, x, z, e) = {
                let mut l = self.leaky_pipes.borrow_mut();
                let p = &mut l[i];
                p.elapsed = p.elapsed.wrapping_add(dt);
                (p.effect.is_some() && p.elapsed >= p.burst_time.cast_unsigned(), p.x, p.z, p.effect.clone())
            };
            if burst {
                self.burst_pipe(x, z);
                if let Some(e) = e {
                    e.stop(VisualEffectTransitionType(0));
                }
                let mut l = self.leaky_pipes.borrow_mut();
                if i < l.len() {
                    l.remove(i);
                }
                continue;
            }
            i += 1;
        }
        if !self.leaky_pipes.borrow().is_empty() || !self.st.borrow().leaks_in_wait.is_empty() {
            return;
        }
        let city = ctx().city();
        if let Some(layer) = city.get_disaster_layer() {
            layer.unregister_disaster_locations(self.as_disaster_instance().as_ref());
            layer.disaster_has_ended();
        }
        self.shutdown();
    }

    /// Does nothing if the level is unchanged. Otherwise stores the new level and gives every leak a fresh leak effect with a new burst time and message.
    pub fn do_view_level_change(&self, level: i32) {
        if level == self.st.borrow().view_level {
            return;
        }
        self.st.borrow_mut().view_level = level;
        let mut i = 0;
        while i < self.leaky_pipes.borrow().len() {
            self.create_leak_effect_at(i);
            i += 1;
        }
    }

    /// Stops and releases the first leak found at the cell and removes it from the list.
    pub fn stop_leak_at_cell(&self, x: i32, z: i32) {
        let pos = self.leaky_pipes.borrow().iter().position(|p| p.x == x && p.z == z);
        let Some(i) = pos else { return };
        let e = self.leaky_pipes.borrow_mut()[i].effect.take();
        if let Some(e) = e {
            e.stop(VisualEffectTransitionType(1));
        }
        let node = self.leaky_pipes.borrow_mut().remove(i);
        drop(node);
    }

    /// Stops the leak at an occupant's cell, if the occupant is a pipe (identified by its type) that exposes the occupant-query interface. Return values are unused.
    fn stop_leak_of_occupant(&self, occ: &dyn OccupantInterface) {
        if occ.get_type() != PIPE_OCCUPANT_TYPE {
            return;
        }
        let Some(net) = occ.as_pipe_occupant() else {
            return;
        };
        let (mut x, mut z) = (0u32, 0u32);
        net.get_occupied_cell(&mut x, &mut z);
        self.stop_leak_at_cell(x.cast_signed(), z.cast_signed());
    }

    /// Handles an occupant being inserted by stopping any leak at its cell.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        self.stop_leak_of_occupant(&**occ);
    }

    /// Handles an occupant being removed, in the same way as insertion.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        self.stop_leak_of_occupant(&**occ);
    }

    /// Dispatches messages: a property-holder message whose object lacks the pipe property is treated as an occupant insertion; a view-level change message applies the level carried in its second data word; an animation tick passes its tick count on; an occupant removal message is handled as removal. Always returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let _keep = self.me.upgrade();
        // GetData2 of ViewLevel (the level) and of AnimationTick (the elapsed ms): the catalog
        // types carry no data2 yet, so the slot is read off the message.
        match_msg!(msg {
            msg::OccupantInserted(m) => {
                let occ = m.occupant.expect("DoMessage 0x99ef1142: null occupant");
                let h = occ.as_property_holder().expect("DoMessage 0x99ef1142: null property holder");
                if h.has_property(PROP_SKIP_OCCUPANT_INSERTED) {
                    return true;
                }
                self.do_occupant_inserted(&occ);
            }
            msg::ViewLevel(m) => {
                // GetVoid2 is a pointer to the new level (View3DWin sends `&level`, its first
                // int), dereferenced as the original does; truncating the pointer itself gave
                // DoViewLevelChange a garbage level that matched no view and stopped every leak.
                let p = m.new_info_ptr.wrap::<usize>() as *const i32;
                assert!(!p.is_null(), "DoMessage 0xc6cdbf1a: GetVoid2 null (the original dereferences it)");
                // SAFETY: the sender's level, alive for the synchronous MessageSend.
                self.do_view_level_change(unsafe { *p });
            }
            msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
            msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("DoMessage 0x99ef1143: null occupant");
                self.do_occupant_removed(&occ);
            }
            _ => {}
        });
        true
    }
}

impl Object for DisasterInstancePipeBurst {
    // interface answers this instance's own interface and otherwise falls back to the base implementation. Release is the base's; when the count drops below 2 the destructor runs, shutting down if started.
    framework::interfaces! { DisasterInstancePipeBurst [ref_count => DisasterInstancePipeBurst::drop_d2] {
        dyn DisasterInstance,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstancePipeBurst {
    fn shutdown(&self) -> bool {
        DisasterInstancePipeBurst::shutdown(self)
    }
    /// Returns the manager as its disaster-manager interface, or None when there is none.
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone()
    }
    /// Returns the fixed id 0x4a1332e8.
    fn get_id(&self) -> i32 {
        PIPE_BURST_DISASTER_ID.cast_signed()
    }
    /// Always returns false and leaves both outputs untouched.
    fn get_location(&self, _a0: &mut i32, _a1: &mut i32) -> bool {
        false
    }
    /// Always returns phase 1.
    fn get_phase(&self) -> i32 {
        1
    }
}

impl MessageTarget2Interface for DisasterInstancePipeBurst {
    /// Message entry point; forwards to the implementation.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

/// The pipe burst disaster manager: a `DisasterManager` (`base`) plus the watered pipe filter
/// in `filter`.
pub struct DisasterManagerPipeBurst {
    /// Self handle: `as_isc4_disaster_manager` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The disaster manager.
    pub base: DisasterManager,
    /// The filter used by `AttemptDisasterStart`, with a reference added.
    pub filter: RefCell<Option<Rc<WateredPipeFilter>>>,
}

impl DisasterManagerPipeBurst {
    /// Builds the manager with the base state initialised and its filter slot empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new(), filter: RefCell::new(None) })
    }

    /// Destroys the manager by running the base-class destructor.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Returns this manager as its disaster-manager interface.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Returns the class id 0x4a132fdf.
    pub fn get_gzclsid(&self) -> u32 {
        DISASTER_MANAGER_PIPE_BURST_CLSID
    }

    /// Returns the id 0x4a1332e8.
    pub fn get_id(&self) -> i32 {
        PIPE_BURST_DISASTER_ID.cast_signed()
    }

    /// Always returns true; standard messages need no handling.
    pub fn on_standard_message(&self, _msg: &MessageRef) -> bool {
        true
    }

    /// Runs base initialisation. If there is no filter yet, creates a watered-pipe filter using the city's plumbing simulator, taking a reference to each. Returns true.
    pub fn init(&self) -> bool {
        self.base.init();
        if self.filter.borrow().is_some() {
            return true;
        }
        let f = WateredPipeFilter::new();
        *self.filter.borrow_mut() = Some(f.clone());
        let city = ctx().city();
        *f.plumbing.borrow_mut() = city.get_plumbing_simulator();
        true
    }

    /// Releases the filter's plumbing simulator and the filter itself, clearing the filter slot, then runs the base shutdown. Returns true.
    pub fn shutdown(&self) -> bool {
        let f = self.filter.borrow_mut().take();
        if let Some(f) = f {
            *f.plumbing.borrow_mut() = None;
        }
        self.base.shutdown();
        true
    }

    /// Creates a pipe-burst instance for a pipe occupant and initialises it with that pipe; returns it as a disaster instance, or None if initialisation fails. Temporary references are released, since the manager's list holds the instance. Panics if the occupant is not a pipe.
    pub fn create_disaster_instance(occ: &Rc<dyn OccupantInterface>) -> Option<Rc<DisasterInstancePipeBurst>> {
        let inst = DisasterInstancePipeBurst::new();
        let net = occ.as_pipe_occupant().expect("CreateDisasterInstance: the occupant is not a cISC4NetworkOccupant");
        let pipe = PipeRef { net, occ: occ.clone() };
        let ok = inst.init(&pipe);
        drop(pipe);
        if ok { Some(inst) } else { None }
    }

    /// Chooses a random start cell with a time-seeded generator, x in [0, `CellCountX`) and z in [0, `CellCountZ`). Spirals outward across [0, `CellCountX` - 1] x [0, `CellCountZ` - 1] (bounds clamped at 0; a start outside stops the search) and creates an instance at the first cell whose occupant the filter accepts, returning it. Returns None if no cell qualifies.
    pub fn attempt_disaster_start(&self) -> Option<Rc<DisasterInstancePipeBurst>> {
        let city = ctx().city();
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        let mut rng = Random::new(u32::MAX);
        let x = rng.random_uint32_uniform(w.cast_unsigned()).cast_signed();
        let z = rng.random_uint32_uniform(h.cast_unsigned()).cast_signed();
        let mut it = SpiralIterator {
            cur_x: x,
            cur_z: z,
            leg_end_x: x.wrapping_add(1),
            leg_end_z: z,
            min_x: 0,
            min_z: 0,
            max_x: w.wrapping_sub(1),
            max_z: h.wrapping_sub(1),
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        if w <= 0 {
            it.max_x = 0;
        }
        if h <= 0 {
            it.max_z = 0;
        }
        if (z | x) < 0 || it.max_x < x || it.max_z < z {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let om = ctx().occupant_manager();
        let (mut cx, mut cz) = (0i32, 0i32);
        if !it.get_next(&mut cx, &mut cz) {
            return None;
        }
        loop {
            let filter = self.filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
            let mut occ = None;
            if om.get_first_occupant_by_standard_city_cell_filter(&mut occ, cx, cz, filter.as_ref()) {
                let occ = occ.expect("GetFirstOccupantByStandardCityCell: true without an occupant");
                return Self::create_disaster_instance(&occ);
            }
            if !it.get_next(&mut cx, &mut cz) {
                return None;
            }
        }
    }

    /// Creates an instance for the occupant at the given cell if the filter accepts it; otherwise returns None.
    pub fn attempt_disaster_start_at(&self, x: i32, z: i32) -> Option<Rc<DisasterInstancePipeBurst>> {
        let om = ctx().occupant_manager();
        let filter = self.filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut occ = None;
        if !om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, filter.as_ref()) {
            return None;
        }
        let occ = occ.expect("GetFirstOccupantByStandardCityCell: true without an occupant");
        Self::create_disaster_instance(&occ)
    }
}

impl Object for DisasterManagerPipeBurst {
    // Uses the manager's own interface lookup and the base class's AddRef and Release, which have no side effects, so the default unknown-interface behaviour applies.
    framework::interfaces! { DisasterManagerPipeBurst {
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerPipeBurst {
    /// Forwards to init.
    fn init(&self) -> bool {
        DisasterManagerPipeBurst::init(self)
    }
    /// Forwards to shutdown.
    fn shutdown(&self) -> bool {
        DisasterManagerPipeBurst::shutdown(self)
    }
    /// Forwards to the id getter.
    fn get_id(&self) -> i32 {
        DisasterManagerPipeBurst::get_id(self)
    }
    /// Returns whether an instance was started (true when the start attempt yields one).
    fn attempt_disaster_start(&self) -> bool {
        DisasterManagerPipeBurst::attempt_disaster_start(self).is_some()
    }
    /// Returns whether an instance was started at the given cell.
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        DisasterManagerPipeBurst::attempt_disaster_start_at(self, x, z).is_some()
    }
    framework::delegate! { to self.base;
        /// Inherited from the base manager: adds an instance to its list.
        fn add_instance_to_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>);
        /// Inherited from the base manager: removes an instance from its list.
        fn remove_instance_from_list(&self, inst: Option<&Rc<dyn DisasterInstance>>) -> bool;
        /// Inherited from the base manager: the number of active instances.
        fn get_active_instance_count(&self) -> i32;
        /// Inherited from the base manager: the list of instances.
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl MessageTarget2Interface for DisasterManagerPipeBurst {
    /// Dispatches messages through the base manager's handler, together with this class's standard-message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod watered_pipe_filter_faces {
    use super::*;
    use av_testkit::original;

    /// The filter answers the serializable, unknown and occupant-filter interfaces and no others; its write, read and class-id methods come from the base class. Callers holding it as an occupant filter may ask for the serializable interface in order to save it, so removing that answer would make saving fail.
    #[test]
    fn answers_cigzserializable_like_its_base() {
        let qi = original!(
            "cSC4OccupantFilter::InterfaceLookup",
            "cIGZSerializable 0xe4fda3d4 is the first IID the inherited InterfaceLookup answers"
        );
        let f = WateredPipeFilter::new();
        let s = f.role::<dyn Serializable>().unwrap_or_else(|| panic!("{qi}"));
        assert_eq!(Rc::as_ptr(&s).cast::<u8>(), Rc::as_ptr(&f).cast::<u8>(), "{qi}: one object");
        assert_eq!(s.get_gzclsid(), 0xa9c7_4dc9, "{qi}: the base's GetGZCLSID");
        assert!(f.role::<dyn Object>().is_some(), "{qi}");
        assert!(f.role::<dyn OccupantFilterInterface>().is_some(), "{qi}");
        assert!(f.role::<dyn PlumbingSimulatorInterface>().is_none(), "{qi}: nothing else");
    }
}

#[cfg(test)]
mod view_level_message {
    use super::*;
    use framework::message2::{Message2 as _, StandardMessage};

    /// The view-level message stores the level its data points at, so the pointer is dereferenced to read the level.
    /// The sender passes a pointer to the level. Using the pointer bits as the level left the burst in a view that never matches, so the leaks were recreated for a nonexistent level.
    #[test]
    fn stores_the_pointed_level() {
        let pb = DisasterInstancePipeBurst::new();
        for level in [1u32, 3] {
            let m = StandardMessage::with_type(0xc6cd_bf1a);
            let old = 0u32;
            m.set_data(1, &raw const old as u64);
            m.set_data(2, &raw const level as u64);
            let m: MessageRef = m;
            assert!(pb.do_message_impl(&m));
            assert_eq!(pb.st.borrow().view_level, level.cast_signed());
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_state;

//! The initializer also fills the header constants (kPercentageZero/OneHundred, `k_zero/k_one`, kColorToLuminance, kColor*, kColorARGB8*). They are kept once, in the module where their header types live.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use ::av_lib::response_curve::{CurveControlPoint, ResponseCurve};
use av_api::msg::{self, match_msg};
use av_api::prelude::ctx;
use av_iface::sl;
use av_iface::*;
use framework::EngineString;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use crate::disaster_layer::DisasterManager;

/// Salt `XORed` into the earthquake random generator's seed.
pub const EARTHQUAKE_RANDOM_SALT: u32 = 0x6c09_c1ab;

/// Random generator for earthquake placement, seeded from the local time counted as a program-start generator's ([`static_random_seed`]) `XORed` with the salt.
/// Seeded on first use or in [`global_init`], not at module load. The seed is the wall clock either way.
pub static EARTHQUAKE_RAND_GEN: LazyLock<Mutex<Random>> =
    LazyLock::new(|| Mutex::new(Random::new(static_random_seed(local_now(), EARTHQUAKE_RANDOM_SALT))));

thread_local! {
    /// Brush strength at the epicenter as a function of quake intensity.
    pub static K_BRUSH_STRENGTH_AT_EPICENTER_VS_QUAKE_INTENSITY: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());
    /// Brush width at the epicenter as a function of quake intensity.
    pub static K_BRUSH_WIDTH_AT_EPICENTER_VS_QUAKE_INTENSITY: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());
    /// Brush strength as a function of distance from the epicenter.
    pub static K_BRUSH_STRENGTH_VS_DISTANCE: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());
    /// Brush width as a function of distance from the epicenter.
    pub static K_BRUSH_WIDTH_VS_DISTANCE: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());

    /// Whether static initialization has run.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
    /// Distance between visual effects: 40.0.
    pub static K_DIST_BETWEEN_EFFECTS: Cell<f32> = const { Cell::new(40.0) };
    /// Fault-line curviness: 30.0.
    pub static K_FAULT_LINE_CURVINESS: Cell<f32> = const { Cell::new(30.0) };
    /// Maximum fault-line slope variation: 20 degrees, in radians.
    pub static K_MAX_FAULT_LINE_SLOPE_VARIATION: Cell<f32> = const { Cell::new(f32::from_bits(0x3eb2_b8c3)) };
    /// Brush travel speed: 25.0.
    pub static K_BRUSH_TRAVEL_SPEED: Cell<f32> = const { Cell::new(25.0) };
    /// Distance between automata repulsors: 100.0.
    pub static K_DIST_BETWEEN_AUTOMATA_REPULSORS: Cell<f32> = const { Cell::new(100.0) };

}

/// Global initializer: sets the header constants, then seeds the random generator and creates the four empty response curves, in that order. Each curve is destroyed at exit.
pub fn global_init() {
    LazyLock::force(&EARTHQUAKE_RAND_GEN);
    K_BRUSH_STRENGTH_AT_EPICENTER_VS_QUAKE_INTENSITY.with(|_| ());
    K_BRUSH_WIDTH_AT_EPICENTER_VS_QUAKE_INTENSITY.with(|_| ());
    K_BRUSH_STRENGTH_VS_DISTANCE.with(|_| ());
    K_BRUSH_WIDTH_VS_DISTANCE.with(|_| ());
}

/// Object IDs of the instance and the manager, and the disaster-manager ID that Init requests from the layer.
pub const DISASTER_EARTHQUAKE_ID: u32 = 0x4296_3812;
/// Class ID of the earthquake disaster manager.
pub const DISASTER_MANAGER_EARTHQUAKE_CLSID: u32 = 0x0a08_6bd3;
/// Priority of the instance as a tickable object (Init/Shutdown: `movl $0xc0, %edx`).
pub const EARTHQUAKE_TICK_PRIORITY: u32 = 0xc0;
/// Interface ID used to request the tuning exemplar.
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;
/// Tuning exemplar key: type 0x6534284a, group 0x29b6c670, instance 2.
pub const TUNING_KEY: (u32, u32, u32) = (0x6534_284a, 0x29b6_c670, 2);
/// Property ids 0x4a08c500..0x4a08c509 of the tuning exemplar (`ReadTuningParameters`).
pub const TUNING_PROPERTY_BASE: u32 = 0x4a08_c500;

use crate::disaster_layer::sl_atm;

use framework::x86::cvttss2si64;

// Sine and cosine using the x86 libm implementation, returned as (sin, cos). A test below checks the fault line it feeds.
use framework::x86_libm::sincosf;

/// Union of two rectangles: the minimum of the top-left corners and the maximum of the bottom-right corners.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

/// Empty rectangle, the starting point for deformation bounds: x1 and y1 are `i32::MAX`, x2 and y2 are `i32::MIN`.
const EMPTY_RECT: GridRect<i32> = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };

/// Floor via magic-number rounding: computes (v - 0.5) + 12582912.0, takes the integer from the low mantissa bits, and adds one when v equals the next integer (ordered comparison).
fn floor_by_magic(v: f32) -> i32 {
    let t = (-0.5_f32 + v) + 12_582_912.0_f32;
    let bits = t.to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001_u32.cast_signed());
    if v == hi.to_f32_lossy() { hi } else { lo }
}

fn rand_range(lo: f64, hi: f64) -> f64 {
    EARTHQUAKE_RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).random_double_range_uniform(lo, hi)
}

/// Builds the transform used when placing a particle effect: two leading fields are set to 1,
/// the rotation is the identity (all nine entries written), then the translation (x, alt, z)
/// and a trailing value set to 1.0.
fn transform_at(x: f32, alt: f32, z: f32) -> Transform {
    let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
    Transform {
        generation: 1,
        flags: 1,
        rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
        trans_scale: [x, alt, z, 1.0],
    }
}

use av_iface::get_property_value as prop_f32;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_u32;
use framework::cast::*;

/// Loads a response curve from a property. The float array is read as (x, y) pairs, count / 2 of them. A null property returns false.
fn set_curve_from_property(curve: &mut ResponseCurve, prop: Option<&dyn PropertyInterface>) -> bool {
    let Some(prop) = prop else { return false };
    let value = prop.get_property_value();
    let floats = value.float32_values();
    let pairs = value.get_count() >> 1;
    let mut points = Vec::new();
    for k in 0..pairs as usize {
        let x = floats[2 * k];
        let y = floats[2 * k + 1];
        points.push(CurveControlPoint { x, y });
    }
    curve.set_data(&points)
}

/// Fault-line point: a valid flag, and x and z coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PtOnFaultLine {
    pub valid: bool,
    pub x: f32,
    pub z: f32,
}

/// Cubic Bezier over the first four points, with u = 1 - t and weights u^3, 3u^2 t, 3u t^2, and t^3, summed left to right. Same formula as [`framework::math::eval_bezier`]. Fewer than four points panics.
pub fn eval_bezier(p: &[[f32; 2]], t: f32) -> [f32; 2] {
    let u = 1.0_f32 - t;
    let uu = u * u;
    let tt = t * t;
    let w0 = u * uu;
    let w1 = uu * 3.0 * t;
    let w2 = u * 3.0 * tt;
    let w3 = tt * t;
    [
        p[0][0] * w0 + p[1][0] * w1 + p[2][0] * w2 + p[3][0] * w3,
        p[0][1] * w0 + p[1][1] * w1 + p[2][1] * w2 + p[3][1] * w3,
    ]
}

/// DisasterInstanceEarthquake (sizeof 0x170). Offsets from tools/sc4skel.py.
pub struct DisasterInstanceEarthquake {
    /// Self handle: `as_target`, `as_isc4_disaster_instance` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// Reference count; its last release runs the destructor (Shutdown when started).
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data state (flags, timing, geometry, brushes).
    pub(crate) st: RefCell<EarthquakeState>,
    /// The earthquake manager (its object; `GetManager` gives the interface).
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// `spCity->GetTerrain()` (`AddRef`).
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// `spCity->GetEffectsManager()` (`AddRef`).
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The "Quaker" effects of each side.
    pub effect1: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub effect2: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A list of automata controllers (`AddRef`'d).
    pub repulsors: RefCell<Vec<Rc<dyn AutomataControllerInterface>>>,
}

/// Plain-data state of [`DisasterInstanceEarthquake`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Debug)]
pub struct EarthquakeState {
    pub initialized: bool,
    /// 1 mouse down, 2 deforming, 3 settling, 4 over.
    pub state: i32,
    /// quake intensity (0.1 from the constructor, up to 1.0 while the mouse is down).
    pub intensity: f32,
    /// Position as a 2D vector: x and z.
    pub epicenter: [f32; 2],
    /// City size minus one (x, z).
    pub max_x: f32,
    pub max_z: f32,
    /// Time in the current phase (microseconds).
    pub phase_time: u32,
    /// Time since the last shake effect.
    pub shake_time: u32,
    /// Cos and sin of the fault line's slope.
    pub fault_cos: f32,
    pub fault_sin: f32,
    /// A list of 2D vectors: the two Bezier control polygons.
    pub fault_line1: Vec<[f32; 2]>,
    pub fault_line2: Vec<[f32; 2]>,
    /// Each half of the line ran off the city.
    pub line1_done: bool,
    pub line2_done: bool,
    /// Bezier parameter step, and the parameter.
    pub t_step: f32,
    pub t: f32,
    /// Distance since each side's last particle effect.
    pub dist_since_effect1: f32,
    pub dist_since_effect2: f32,
    /// The previous point of each side.
    pub prev1_valid: bool,
    pub prev1: [f32; 2],
    pub prev2_valid: bool,
    pub prev2: [f32; 2],
    /// Distance travelled by the brushes, and distance due by the elapsed time.
    pub distance: f32,
    pub travel: f32,
    /// Brush strength and width at the epicenter.
    pub strength_at_epicenter: f32,
    pub width_at_epicenter: f32,
    /// `TerrainBrushParameters` of each side.
    pub brush1: TerrainBrushParameters,
    pub brush2: TerrainBrushParameters,
}

impl Default for EarthquakeState {
    /// The constructor's values: the intensity 0.1, the epicenter {-`f32::MAX`, -`f32::MAX`}, the two brushes created, and every other field zero.
    fn default() -> Self {
        Self {
            initialized: false,
            state: 0,
            intensity: f32::from_bits(0x3dcc_cccd),
            epicenter: [f32::from_bits(0xff7f_ffff), f32::from_bits(0xff7f_ffff)],
            max_x: 0.0,
            max_z: 0.0,
            phase_time: 0,
            shake_time: 0,
            fault_cos: 0.0,
            fault_sin: 0.0,
            fault_line1: Vec::new(),
            fault_line2: Vec::new(),
            line1_done: false,
            line2_done: false,
            t_step: 0.0,
            t: 0.0,
            dist_since_effect1: 0.0,
            dist_since_effect2: 0.0,
            prev1_valid: false,
            prev1: [0.0, 0.0],
            prev2_valid: false,
            prev2: [0.0, 0.0],
            distance: 0.0,
            travel: 0.0,
            strength_at_epicenter: 0.0,
            width_at_epicenter: 0.0,
            brush1: DisasterInstanceEarthquake::initial_brush(),
            brush2: DisasterInstanceEarthquake::initial_brush(),
        }
    }
}

impl DisasterInstanceEarthquake {
    /// The brush the constructor sets up: size -1, a byte flag set to 1, two values set to 1.0,
    /// a value of 3 and a value of 100.0; the rest is uninitialized heap in the original, 0 here.
    fn initial_brush() -> TerrainBrushParameters {
        TerrainBrushParameters {
            size: -1,
            amount: 1,
            scale_a: 1.0,
            scale_b: 1.0,
            redisplay_flags: 3,
            altitude: 100.0,
            ..Default::default()
        }
    }

    /// Constructor: the two-float pair is set to {0.1, -`f32::MAX`}, the next field to -`f32::MAX`, the vectors start empty, the two brushes are created, and the remaining fields start at zero.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(EarthquakeState::default()),
            manager: RefCell::new(None),
            terrain: RefCell::new(None),
            effects_manager: RefCell::new(None),
            effect1: RefCell::new(None),
            effect2: RefCell::new(None),
            repulsors: RefCell::new(Vec::new()),
        })
    }

    fn this_ptr32(&self) -> u32 {
        (std::ptr::from_ref::<Self>(self) as usize).trunc::<u32>()
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("cSC4DisasterInstanceEarthquake: null terrain (+0x30)")
    }

    /// Returns this object as an `DisasterInstance`.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    /// Damaged occupants count: always 0.
    pub fn get_damaged_occupants_count(&self) -> i32 {
        0
    }

    /// Destructor: shuts down if initialized, then frees the storage of the three vectors. No release is performed.
    pub fn drop_d2(&self) {
        if self.st.borrow().initialized {
            DisasterInstanceEarthquake::shutdown(self);
        }
        let r = std::mem::take(&mut *self.repulsors.borrow_mut());
        drop(r);
        self.st.borrow_mut().fault_line2.clear();
        self.st.borrow_mut().fault_line1.clear();
    }

    /// Returns the typical fault-line slope. It is drawn once, as a uniform random value in [0, 3.1415927), and cached.
    pub fn get_typical_fault_line_slope() -> f32 {
        if THREAD_STATE.with(|tls| tls.sb_fault_line_slope_inited.get()) {
            return THREAD_STATE.with(|tls| tls.s_fault_line_slope.get());
        }
        let v = rand_range(0.0, 3.1415927410125732).to_f32_lossy();
        THREAD_STATE.with(|tls| tls.s_fault_line_slope.set(v));
        THREAD_STATE.with(|tls| tls.sb_fault_line_slope_inited.set(true));
        v
    }

    /// Builds the fault line. The slope is the starting slope plus a random variation within +/- the maximum slope variation (summed in f64). Its sine and cosine are stored, then a step of (`max_x` + 1) / 3 is taken, with four control points per side. Each point is offset across the line by a random amount within +/- curviness: one draw for the second point, two for each after it. Six draws are made (seven including the first slope), in this order, with float operations performed in this order.
    pub fn compute_fault_line(&self) {
        let slope = Self::get_typical_fault_line_slope();
        let var = K_MAX_FAULT_LINE_SLOPE_VARIATION.get();
        let r1 = rand_range(f64::from(-var), f64::from(var));
        let (s, c) = sincosf((f64::from(slope) + r1).to_f32_lossy());
        self.st.borrow_mut().fault_cos = c;
        self.st.borrow_mut().fault_sin = s;
        let n = -s;
        let [ex, ez] = self.st.borrow().epicenter;
        let step = (self.st.borrow().max_x + 1.0) / 3.0;
        let mut l1: Vec<[f32; 2]> = Vec::with_capacity(4);
        let mut l2: Vec<[f32; 2]> = Vec::with_capacity(4);
        l1.push([ex, ez]);
        let dx = c * step;
        let dz = s * step;
        l2.push([ex, ez]);
        let curv = K_FAULT_LINE_CURVINESS.get();
        let r5 = rand_range(f64::from(-curv), f64::from(curv)).to_f32_lossy();
        let base_z_minus = ez - dz;
        let base_x_plus = dx + ex;
        let base_x_minus = ex - dx;
        let base_z_plus = ez + dz;
        let cross_offset = c * r5;
        l1.push([n * r5 + base_x_minus, base_z_minus + cross_offset]);
        l2.push([r5 * s + base_x_plus, base_z_plus - cross_offset]);
        let curv = K_FAULT_LINE_CURVINESS.get();
        let r8 = rand_range(f64::from(-curv), f64::from(curv)).to_f32_lossy();
        let curv = K_FAULT_LINE_CURVINESS.get();
        let r9 = rand_range(f64::from(-curv), f64::from(curv)).to_f32_lossy();
        let second_x_minus = base_x_minus - dx;
        let second_z_minus = base_z_minus - dz;
        let second_x_plus = base_x_plus + dx;
        let second_z_plus = base_z_plus + dz;
        l1.push([n * r8 + second_x_minus, r8 * c + second_z_minus]);
        l2.push([n * r9 + second_x_plus, r9 * c + second_z_plus]);
        let curv = K_FAULT_LINE_CURVINESS.get();
        let r12 = rand_range(f64::from(-curv), f64::from(curv)).to_f32_lossy();
        let curv = K_FAULT_LINE_CURVINESS.get();
        let r13 = rand_range(f64::from(-curv), f64::from(curv)).to_f32_lossy();
        let third_x_minus = second_x_minus - dx;
        let third_z_minus = second_z_minus - dz;
        let third_x_plus = second_x_plus + dx;
        let third_z_plus = second_z_plus + dz;
        l1.push([n * r12 + third_x_minus, r12 * c + third_z_minus]);
        l2.push([third_x_plus + n * r13, third_z_plus + r13 * c]);
        let mut st = self.st.borrow_mut();
        st.fault_line1.append(&mut l1);
        st.fault_line2.append(&mut l2);
    }

    /// Creates a particle effect by name at (x, terrain height, z). The output is cleared first. On success the source transform is set and the effect starts. Unless `keep` is set, the effect is released and cleared. Returns 0, or the failing call's result. Callers ignore the return value.
    pub fn create_particle_effect(
        &self,
        name: &str,
        pos: [f32; 2],
        keep: bool,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) {
        *out = None;
        let em = self.effects_manager.borrow().clone().expect("CreateParticleEffect: null effects manager (+0x38)");
        if !em.create_visual_effect_by_name(name, out) {
            return;
        }
        let (x, z) = (pos[0], pos[1]);
        let alt = self.terrain().get_altitude(x, z);
        let fx = out.clone().expect("CreateParticleEffect: null effect");
        fx.set_source_transform(&transform_at(x, alt, z));
        fx.start(VisualEffectTransitionType(0));
        drop(fx);
        if keep {
            return;
        }
        *out = None;
    }

    /// Reads tuning parameters from the exemplar identified by `TUNING_KEY`. If it is absent, nothing is read. Loads the four curves, the effect distance, the curviness, and the maximum slope variation (converted from degrees to radians). Also loads the brush travel speed (divided by 1,000,000), the shake interval (unsigned), and the automata repulsor distance.
    pub fn read_tuning_parameters() {
        let key = PersistResourceKey { type_id: TUNING_KEY.0, group_id: TUNING_KEY.1, instance_id: TUNING_KEY.2 };
        let Some(ex) = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &key) else { return };
        let h = ex.as_isc_property_holder().expect("ReadTuningParameters: exemplar without property holder");
        let curves = [
            &K_BRUSH_STRENGTH_AT_EPICENTER_VS_QUAKE_INTENSITY,
            &K_BRUSH_WIDTH_AT_EPICENTER_VS_QUAKE_INTENSITY,
            &K_BRUSH_STRENGTH_VS_DISTANCE,
            &K_BRUSH_WIDTH_VS_DISTANCE,
        ];
        for (i, c) in curves.into_iter().enumerate() {
            let p = h.get_property(TUNING_PROPERTY_BASE + i.trunc::<u32>());
            c.with(|c| set_curve_from_property(&mut c.borrow_mut(), p.as_deref()));
        }
        let f = |id: u32, k: &'static std::thread::LocalKey<Cell<f32>>| {
            let mut v = k.get();
            if prop_f32(&*h, TUNING_PROPERTY_BASE + id, &mut v) {
                k.set(v);
            }
        };
        f(4, &K_DIST_BETWEEN_EFFECTS);
        f(5, &K_FAULT_LINE_CURVINESS);
        f(6, &K_MAX_FAULT_LINE_SLOPE_VARIATION);
        K_MAX_FAULT_LINE_SLOPE_VARIATION
            .set((f64::from(K_MAX_FAULT_LINE_SLOPE_VARIATION.get()) * 0.017453293005625408_f64).to_f32_lossy());
        f(7, &K_BRUSH_TRAVEL_SPEED);
        K_BRUSH_TRAVEL_SPEED.set(K_BRUSH_TRAVEL_SPEED.get() / 1_000_000.0_f32);
        let mut u = THREAD_STATE.with(|tls| tls.k_micro_secs_between_shake_effects.get());
        if prop_u32(&*h, TUNING_PROPERTY_BASE + 8, &mut u) {
            THREAD_STATE.with(|tls| tls.k_micro_secs_between_shake_effects.set(u));
        }
        f(9, &K_DIST_BETWEEN_AUTOMATA_REPULSORS);
    }

    /// Static shutdown: marks static initialization as no longer done and returns true.
    pub fn static_shutdown() -> bool {
        INITED.set(false);
        true
    }

    /// Static initialization, run once. Registers shutdown with the game service and reads the tuning parameters.
    pub fn static_init() -> bool {
        if INITED.get() {
            return true;
        }
        INITED.set(true);
        register_static_shutdown();
        Self::read_tuning_parameters();
        true
    }

    /// Returns the next pair of points along the fault line. Returns false if both sides are already done. Each unfinished side evaluates its Bezier at the current parameter. A point with x or z negative, or beyond the map's maximum, ends that side, and so does NaN. Then the parameter advances by its step and the function returns true.
    pub fn get_next_points_on_fault_line(&self, a: &mut PtOnFaultLine, b: &mut PtOnFaultLine) -> bool {
        if self.st.borrow().line1_done && self.st.borrow().line2_done {
            return false;
        }
        a.valid = !self.st.borrow().line1_done;
        b.valid = !self.st.borrow().line2_done;
        if a.valid {
            let p = eval_bezier(&self.st.borrow().fault_line1, self.st.borrow().t);
            a.x = p[0];
            a.z = p[1];
            if a.x >= 0.0 {
                if !(a.z >= 0.0) || !(self.st.borrow().max_x >= a.x) || !(self.st.borrow().max_z >= a.z) {
                    a.valid = false;
                    self.st.borrow_mut().line1_done = true;
                }
            } else {
                a.valid = false;
                self.st.borrow_mut().line1_done = true;
            }
        }
        if b.valid {
            let p = eval_bezier(&self.st.borrow().fault_line2, self.st.borrow().t);
            b.x = p[0];
            b.z = p[1];
            if b.x >= 0.0 {
                if !(b.z >= 0.0) || !(self.st.borrow().max_x >= b.x) || !(self.st.borrow().max_z >= b.z) {
                    b.valid = false;
                    self.st.borrow_mut().line2_done = true;
                }
            } else {
                b.valid = false;
                self.st.borrow_mut().line2_done = true;
            }
        }
        let mut st = self.st.borrow_mut();
        st.t += st.t_step;
        true
    }

    /// Places an automata repulsor at (x, terrain height, z) using the city's automata controller manager. If there is no manager, nothing happens. The created controller is reference-counted and kept in the instance's list.
    pub fn place_automata_repulsor(&self, pos: [f32; 2]) {
        let alt = self.terrain().get_altitude(pos[0], pos[1]);
        let city = ctx().city();
        let Some(mgr) = city.get_automata_controller_manager() else { return };
        let name = EngineString::from_str("quake_repulsor");
        let Some(ctl) = mgr.add_controller_from_template_name(None, &name, Some(&[pos[0], alt, pos[1]])) else {
            return;
        };
        self.repulsors.borrow_mut().push(ctl);
    }

    /// Resets both sides and a counter to zero, then places one repulsor per valid point, with step kDistBetweenAutomataRepulsors / (`spCity->SizeX()` * 3.0), until both sides end. Returns false.
    pub fn place_automata_repulsors(&self) -> bool {
        let mut a = PtOnFaultLine::default();
        let mut b = PtOnFaultLine::default();
        let d = K_DIST_BETWEEN_AUTOMATA_REPULSORS.get();
        self.st.borrow_mut().line1_done = false;
        self.st.borrow_mut().line2_done = false;
        self.st.borrow_mut().t = 0.0;
        let city = ctx().city();
        let total_len = city.size_x() * 3.0;
        self.st.borrow_mut().t_step = d / total_len;
        while self.get_next_points_on_fault_line(&mut a, &mut b) {
            if a.valid {
                self.place_automata_repulsor([a.x, a.z]);
            }
            if b.valid {
                self.place_automata_repulsor([b.x, b.z]);
            }
        }
        false
    }

    /// Removes each controller from the city's manager (when there is one) and releases it, leaving the vector empty.
    pub fn release_automata_repulsors(&self) {
        let city = ctx().city();
        let mgr = city.get_automata_controller_manager();
        let list = std::mem::take(&mut *self.repulsors.borrow_mut());
        for c in list {
            if let Some(m) = &mgr {
                m.remove_controller_instance(Some(&c));
            }
            drop(c);
        }
    }

    /// Runs `StaticInit` once, sets max X/Z to city size - 1, caches the terrain, the layer's earthquake manager and effects manager, and clamps the epicenter to [0, max] (negatives become 0). Computes the fault line, schedules the ATM tick (priority 0xc0), starts "`QuakeStart`", resets a counter, enters phase 1 with repulsors (unless already in it), then registers the disaster location and marks it begun on the layer. Returns true.
    pub fn init(&self, x: i32, z: i32) -> bool {
        if !INITED.get() {
            Self::static_init();
        }
        self.st.borrow_mut().initialized = true;
        let city = ctx().city();
        let mx = city.size_x() + -1.0;
        self.st.borrow_mut().max_x = mx;
        let mz = city.size_z() + -1.0;
        self.st.borrow_mut().max_z = mz;
        *self.terrain.borrow_mut() = city.get_terrain();
        let layer = city.get_disaster_layer().expect("cSC4DisasterInstanceEarthquake::Init: no disaster layer");
        if let Some(m) = layer.get_disaster_manager(DISASTER_EARTHQUAKE_ID) {
            *self.manager.borrow_mut() = Some(m);
        }
        *self.effects_manager.borrow_mut() = city.get_effects_manager();
        let fx = x.to_f32_lossy();
        let fz = z.to_f32_lossy();
        let mut ep = [fx, fz];
        if x < 0 {
            ep[0] = 0.0;
        } else if fx > mx {
            ep[0] = mx;
        }
        if z < 0 {
            ep[1] = 0.0;
        } else if fz > mz {
            ep[1] = mz;
        }
        self.st.borrow_mut().epicenter = ep;
        self.compute_fault_line();
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.add_tickable_object(Some(&t), EARTHQUAKE_TICK_PRIORITY);
        }
        let mut tmp = None;
        self.create_particle_effect("QuakeStart", ep, false, &mut tmp);
        self.st.borrow_mut().shake_time = 0;
        if self.st.borrow().state != 1 {
            self.st.borrow_mut().phase_time = 0;
            self.st.borrow_mut().state = 1;
            self.place_automata_repulsors();
        }
        let (mut cx, mut cz) = (0i32, 0i32);
        let ep = self.st.borrow().epicenter;
        city.position_to_cell(ep[0], ep[1], &mut cx, &mut cz);
        let me = self.as_disaster_instance();
        layer.register_disaster_location(me.as_ref(), cx, cz, None, 0, false);
        layer.disaster_has_begun(me.as_ref());
        true
    }

    /// Zeroes the distances and sets epicenter strength and width from the intensity curves. Clears previous points, resets brush 1's size and flag byte, sets flags to 3, and copies brush 1 into brush 2. Keeps two "Quaker" effects alive, resets both sides with step 8 / (`SizeX` * 3), and begins a long terrain operation. If the sound service is present, starts rumble events 0xea451903 and 0xca45190f keyed on the low 32 bits of the object's address and the next value.
    pub fn start_deformation(&self) {
        self.st.borrow_mut().distance = 0.0;
        self.st.borrow_mut().travel = 0.0;
        let i = self.st.borrow().intensity;
        let s = K_BRUSH_STRENGTH_AT_EPICENTER_VS_QUAKE_INTENSITY.with(|c| c.borrow().get_output_value(i));
        self.st.borrow_mut().strength_at_epicenter = s;
        let i = self.st.borrow().intensity;
        let w = K_BRUSH_WIDTH_AT_EPICENTER_VS_QUAKE_INTENSITY.with(|c| c.borrow().get_output_value(i));
        self.st.borrow_mut().width_at_epicenter = w;
        self.st.borrow_mut().prev1_valid = false;
        self.st.borrow_mut().prev2_valid = false;
        {
            let mut st = self.st.borrow_mut();
            let b = &mut st.brush1;
            b.size = 0;
            b.amount &= !0xff;
            b.redisplay_flags = 3;
        }
        let b1 = self.st.borrow().brush1;
        self.st.borrow_mut().brush2 = b1;
        let ep = self.st.borrow().epicenter;
        let mut e = None;
        self.create_particle_effect("Quaker", ep, true, &mut e);
        *self.effect1.borrow_mut() = e;
        let mut e = None;
        self.create_particle_effect("Quaker", ep, true, &mut e);
        *self.effect2.borrow_mut() = e;
        self.st.borrow_mut().dist_since_effect2 = 0.0;
        self.st.borrow_mut().line1_done = false;
        self.st.borrow_mut().line2_done = false;
        self.st.borrow_mut().t = 0.0;
        self.st.borrow_mut().dist_since_effect1 = 0.0;
        let city = ctx().city();
        let total_len = city.size_x() * 3.0;
        self.st.borrow_mut().t_step = 8.0 / total_len;
        let terrain = self.terrain();
        terrain.begin_long_terrain_operation();
        let Some(ss) = ctx().try_ss() else { return };
        let [x, z] = self.st.borrow().epicenter;
        let alt = terrain.get_altitude(x, z);
        let this = self.this_ptr32();
        ss.post_event_data(0xea45_1903, 0x2a38_36f0, this, 0, 0);
        let [x, z] = self.st.borrow().epicenter;
        let ai = cvttss2si64(alt).trunc::<u32>();
        ss.post_event_data(0xca45_190f, this, cvttss2si64(x).trunc::<u32>(), ai, cvttss2si64(z).trunc::<u32>());
        let this1 = this.wrapping_add(1);
        ss.post_event_data(0xea45_1903, 0xca38_3686, this1, 0, 0);
        let [x, z] = self.st.borrow().epicenter;
        ss.post_event_data(0xca45_190f, this1, cvttss2si64(x).trunc::<u32>(), ai, cvttss2si64(z).trunc::<u32>());
    }

    /// Runs once. Stops rumble events 0x6a451908 keyed on the object and the next value, releases the automata repulsors and the two effects, removes the ATM tick (0xc0), and releases three held objects. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        let ss = ctx().try_ss();
        if let Some(ss) = &ss {
            let this = self.this_ptr32();
            ss.post_event_data(0x6a45_1908, this, 0, 0, 0);
            ss.post_event_data(0x6a45_1908, this.wrapping_add(1), 0, 0, 0);
        }
        self.release_automata_repulsors();
        let e = self.effect1.borrow_mut().take();
        drop(e);
        let e = self.effect2.borrow_mut().take();
        drop(e);
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.remove_tickable_object(Some(&t), EARTHQUAKE_TICK_PRIORITY);
        }
        let e = self.effects_manager.borrow_mut().take();
        drop(e);
        let t = self.terrain.borrow_mut().take();
        drop(t);
        let m = self.manager.borrow_mut().take();
        drop(m);
        drop(ss);
        true
    }

    /// While intensity is below 1.0, it grows by dt * 1e-7, clamped at 1.0. Every kMicroSecsBetweenShakeEffects it spawns a "`QuakerShaker`" effect at the epicenter.
    pub fn do_mouse_down_update(&self, dt: u32) {
        let intensity = self.st.borrow().intensity;
        if !(intensity >= 1.0) {
            let next_intensity = (dt.to_f32_lossy()) * 1e-7_f32 + intensity;
            self.st.borrow_mut().intensity = if 1.0 < next_intensity { 1.0 } else { next_intensity };
        }
        let shake_elapsed = dt.wrapping_add(self.st.borrow().shake_time);
        self.st.borrow_mut().shake_time = shake_elapsed;
        if shake_elapsed < THREAD_STATE.with(|tls| tls.k_micro_secs_between_shake_effects.get()) {
            return;
        }
        let mut tmp = None;
        let epicenter = self.st.borrow().epicenter;
        self.create_particle_effect("QuakerShaker", epicenter, false, &mut tmp);
        self.st.borrow_mut().shake_time = 0;
    }

    /// Positions the effect's source transform at (x, terrain altitude, z). The function's floating-point return value is meaningless and unused.
    pub fn place_particle_effect(&self, effect: &dyn VisualEffectInterface, pos: [f32; 2]) {
        let (x, z) = (pos[0], pos[1]);
        let alt = self.terrain().get_altitude(x, z);
        effect.set_source_transform(&transform_at(x, alt, z));
    }

    /// Adds dt * kBrushTravelSpeed to the travel accumulator, then runs floor(travelled / 8) steps of 8 units. Each step takes the next points (returns true if none remain), sets brush strength and width from the curves scaled by epicenter values (returns true if width < 0.002 or strength < 0.001), and applies brushes 17 and 18 from the previous point to the new one on each valid side. It unions the affected rects, emits a particle effect every kDistBetweenEffects, and advances. Afterwards, for each non-empty rect, it calls the terrain's slot 78 and redisplays that region. Returns false. The early true return skips this refresh.
    pub fn do_deformation(&self, dt: u32) -> bool {
        let mut p1 = PtOnFaultLine::default();
        let mut p2 = PtOnFaultLine::default();
        let mut r1 = EMPTY_RECT;
        let mut r2 = EMPTY_RECT;
        let travel = (dt.to_f32_lossy()) * K_BRUSH_TRAVEL_SPEED.get() + self.st.borrow().travel;
        self.st.borrow_mut().travel = travel;
        let steps_f = (travel - self.st.borrow().distance) * 0.125;
        let n = floor_by_magic(steps_f);
        let terrain = self.terrain();
        let mut i = 0;
        while i < n {
            if !self.get_next_points_on_fault_line(&mut p1, &mut p2) {
                return true;
            }
            let d = self.st.borrow().distance;
            let s_ep = self.st.borrow().strength_at_epicenter;
            let strength = K_BRUSH_STRENGTH_VS_DISTANCE.with(|c| c.borrow().get_output_value(d)) * s_ep;
            self.st.borrow_mut().brush2.scale_a = strength;
            self.st.borrow_mut().brush1.scale_a = strength;
            let d = self.st.borrow().distance;
            let w_ep = self.st.borrow().width_at_epicenter;
            let width = K_BRUSH_WIDTH_VS_DISTANCE.with(|c| c.borrow().get_output_value(d)) * w_ep;
            self.st.borrow_mut().brush2.scale_b = width;
            self.st.borrow_mut().brush1.scale_b = width;
            if 0.002_f32 > width {
                return true;
            }
            if 0.001_f32 > self.st.borrow().brush1.scale_a {
                return true;
            }
            let valid1 = p1.valid;
            if valid1 {
                let mut b = self.st.borrow().brush1;
                b.x = p1.x;
                b.z = p1.z;
                let [sx, sz] = if self.st.borrow().prev1_valid { self.st.borrow().prev1 } else { [b.x, b.z] };
                b.start_x = sx;
                b.start_z = sz;
                terrain.apply_brush(0x11, &mut b);
                self.st.borrow_mut().brush1 = b;
                r1 = union_rect(&r1, &b.dirty_rect);
                if self.st.borrow().dist_since_effect1 >= K_DIST_BETWEEN_EFFECTS.get() {
                    let e = self.effect1.borrow().clone();
                    if let Some(e) = e {
                        self.place_particle_effect(&*e, [p1.x, p1.z]);
                    }
                    self.st.borrow_mut().dist_since_effect1 = 0.0;
                }
            }
            let valid2 = p2.valid;
            let mut d2 = self.st.borrow().dist_since_effect2;
            if valid2 {
                let mut b = self.st.borrow().brush2;
                b.x = p2.x;
                b.z = p2.z;
                let [sx, sz] = if self.st.borrow().prev2_valid { self.st.borrow().prev2 } else { [b.x, b.z] };
                b.start_x = sx;
                b.start_z = sz;
                terrain.apply_brush(0x12, &mut b);
                self.st.borrow_mut().brush2 = b;
                r2 = union_rect(&r2, &b.dirty_rect);
                d2 = self.st.borrow().dist_since_effect2;
                if d2 >= K_DIST_BETWEEN_EFFECTS.get() {
                    let e = self.effect2.borrow().clone();
                    if let Some(e) = e {
                        self.place_particle_effect(&*e, [p2.x, p2.z]);
                    }
                    self.st.borrow_mut().dist_since_effect2 = 0.0;
                    d2 = 0.0;
                }
            }
            self.st.borrow_mut().distance += 8.0;
            self.st.borrow_mut().dist_since_effect1 += 8.0;
            self.st.borrow_mut().dist_since_effect2 = d2 + 8.0;
            self.st.borrow_mut().prev1_valid = valid1;
            self.st.borrow_mut().prev1 = [p1.x, p1.z];
            self.st.borrow_mut().prev2_valid = valid2;
            self.st.borrow_mut().prev2 = [p2.x, p2.z];
            i += 1;
        }
        terrain.start_accumulating_texture_updates();
        if r1.x1 <= r1.x2 && r1.y1 <= r1.y2 {
            terrain.redisplay_terrain_rect(true, true, &r1, 3);
        }
        if r2.x1 <= r2.x2 && r2.y1 <= r2.y2 {
            terrain.redisplay_terrain_rect(true, true, &r2, 3);
        }
        false
    }

    /// Calls terrain slot 79, unregisters this disaster's locations from the layer, and marks the disaster ended. Then it holds a reference, removes this instance from the manager's list (no null check), shuts it down, and releases the reference.
    pub fn end_earthquake_action(&self) {
        self.terrain().stop_accumulating_texture_updates();
        let me = self.as_disaster_instance();
        let city = ctx().city();
        if let Some(layer) = city.get_disaster_layer() {
            layer.unregister_disaster_locations(me.as_ref());
            layer.disaster_has_ended();
        }
        framework::refcount::add_ref(self); // Increments the reference count.
        let mgr = self.manager.borrow().clone().expect("EndEarthquakeAction: null manager (+0x28)");
        mgr.remove_instance_from_list(me.as_ref());
        DisasterInstanceEarthquake::shutdown(self);
        framework::refcount::release(self); // Decrements the reference count.
    }

    /// Adds dt to the animation clock. Phase 1 runs the mouse-down update. Phase 2 runs deformation and, when it finishes, moves to phase 3 and ends the terrain's long operation. In phase 3, once more than 3000000 us have elapsed, it moves to phase 4 and calls `end_earthquake_action`.
    pub fn do_animation_tick(&self, dt: u32) {
        let phase_elapsed = self.st.borrow().phase_time.wrapping_add(dt);
        self.st.borrow_mut().phase_time = phase_elapsed;
        let state = self.st.borrow().state;
        match state {
            1 => self.do_mouse_down_update(dt),
            2 => {
                if self.do_deformation(dt) {
                    self.st.borrow_mut().state = 3;
                    self.terrain().end_long_terrain_operation();
                }
            }
            3 if phase_elapsed >= 3_000_001 => {
                self.st.borrow_mut().phase_time = 0;
                self.st.borrow_mut().state = 4;
                self.end_earthquake_action();
            }
            _ => {}
        }
    }
}

/// Static shutdown hook with the `bool (*)(void*)` signature expected by the app's shutdown-callback registration.
fn static_shutdown_callback(_: *mut std::ffi::c_void) -> bool {
    DisasterInstanceEarthquake::static_shutdown()
}

/// Registers the static shutdown callback with the app through
/// `register_shutdown_callback_function`.
/// No null test is made here, as in the original.
fn register_static_shutdown() {
    let app = ctx().sc4();
    app.register_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
}

impl Object for DisasterInstanceEarthquake {
    // interface answers the instance's own interface and otherwise defers to the base implementation; the message-target interface is not answered. Release is the base implementation: when the count drops below 2 on an initialized object, the destructor runs Shutdown. Counted.
    framework::interfaces! { DisasterInstanceEarthquake [ref_count => DisasterInstanceEarthquake::drop_d2] {
        dyn DisasterInstance,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstanceEarthquake {
    fn shutdown(&self) -> bool {
        DisasterInstanceEarthquake::shutdown(self)
    }
    /// Returns the manager stored on this instance, or None if there isn't one.
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone()
    }
    /// Returns the fixed earthquake disaster ID.
    fn get_id(&self) -> i32 {
        DISASTER_EARTHQUAKE_ID.cast_signed()
    }
    /// Always returns false and leaves the outputs untouched.
    fn get_location(&self, _a0: &mut i32, _a1: &mut i32) -> bool {
        false
    }
    /// Always returns phase 1.
    fn get_phase(&self) -> i32 {
        1
    }
}

impl MessageTarget2Interface for DisasterInstanceEarthquake {
    /// Handles the animation tick message by running the animation tick with the message's second data value. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        // The animation tick; `get_data(2)` is the elapsed milliseconds, which
        // `AnimationTick`'s catalog type does not carry yet
        match_msg!(msg {
            msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
            _ => {}
        });
        true
    }
}

/// DisasterManagerEarthquake (sizeof 0x78): DisasterManager and its own slots.
pub struct DisasterManagerEarthquake {
    /// Self handle: `as_isc4_disaster_manager` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The base `DisasterManager` object.
    pub base: DisasterManager,
}

impl DisasterManagerEarthquake {
    /// Constructs the base disaster manager and wraps it in a shared pointer.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new() })
    }

    /// Restores the earthquake manager's vtables, then runs the base manager's teardown.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Returns this object as the base disaster manager interface.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Returns false.
    pub fn attempt_disaster_start(&self) -> bool {
        false
    }

    /// If an instance is already in the list, returns None. Otherwise it creates a new 368-byte earthquake instance, adds it to the list, and calls Init(x, z). Unless it is already in phase 2, it resets a counter, enters phase 2, and calls `StartDeformation`. Returns the instance.
    pub fn attempt_disaster_start_at(&self, x: i32, z: i32) -> Option<Rc<DisasterInstanceEarthquake>> {
        if !self.base.instances.borrow().is_empty() {
            return None;
        }
        let inst = DisasterInstanceEarthquake::new();
        let as_inst: Rc<dyn DisasterInstance> = inst.clone();
        self.base.add_instance_to_list(Some(&as_inst));
        inst.init(x, z);
        if inst.st.borrow().state == 2 {
            return Some(inst);
        }
        inst.st.borrow_mut().phase_time = 0;
        inst.st.borrow_mut().state = 2;
        inst.start_deformation();
        Some(inst)
    }

    /// Returns this manager's class identifier.
    pub fn get_gzclsid(&self) -> u32 {
        DISASTER_MANAGER_EARTHQUAKE_CLSID
    }

    /// Returns the earthquake disaster ID.
    pub fn get_id(&self) -> i32 {
        DISASTER_EARTHQUAKE_ID.cast_signed()
    }

    /// Delegates to the base manager's init.
    pub fn init(&self) -> bool {
        self.base.init()
    }

    /// Accepts the message and always returns true.
    pub fn on_standard_message(&self, _msg: &MessageRef) -> bool {
        true
    }

    /// Delegates to the base manager's shutdown.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }
}

impl Object for DisasterManagerEarthquake {
    // Query interface is inherited from the base manager. Reference counting is also the base's and has no side effects, so the Object defaults apply.
    framework::interfaces! { DisasterManagerEarthquake {
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerEarthquake {
    fn init(&self) -> bool {
        DisasterManagerEarthquake::init(self)
    }
    fn shutdown(&self) -> bool {
        DisasterManagerEarthquake::shutdown(self)
    }
    fn get_id(&self) -> i32 {
        DisasterManagerEarthquake::get_id(self)
    }
    fn attempt_disaster_start(&self) -> bool {
        DisasterManagerEarthquake::attempt_disaster_start(self)
    }
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        DisasterManagerEarthquake::attempt_disaster_start_at(self, x, z).is_some()
    }
    // the base class DisasterManager's slots, not overridden by DisasterManagerEarthquake
    framework::delegate! { to self.base;
        fn add_instance_to_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>);
        fn remove_instance_from_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>) -> bool;
        fn get_active_instance_count(&self) -> i32;
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl MessageTarget2Interface for DisasterManagerEarthquake {
    /// Message handling is the base manager's, with standard messages routed to this class's `OnStandardMessage`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_state;

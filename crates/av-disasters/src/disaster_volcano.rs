//! The av_terrain lava object is built directly and used through its `VolcanoLavaInterface` interface.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::response_curve::{CurveControlPoint, ResponseCurve};
use av_api::msg::{self, MessageServer2Ext as _, match_msg};
use av_api::prelude::ctx;
use av_iface::sl;
use av_iface::*;
use av_terrain::volcano_lava::VolcanoLava;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use crate::disaster_layer::DisasterManager;

/// Disaster id returned by `GetID` on both the instance and the manager, and the id `Init` requests from the layer (`0xc4c90997`).
pub const DISASTER_VOLCANO_ID: u32 = 0xc4c9_0997;
/// Priority of the instance as a tickable object (Init/Shutdown: `movl $0xc0, %edx`).
pub const VOLCANO_TICK_PRIORITY: u32 = 0xc0;
/// Finish message of the `volcano_control` effect. Also the message notification registered in `init` and removed in `shutdown`, and matched in `do_message`.
pub const MSG_VOLCANO_EFFECT_DONE: u32 = <msg::VolcanoEffectDone as av_api::msg::MessageId>::ID;
/// IID of the cISCResExemplar the tuning exemplar is asked for (`ReadTuningParameters`).
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;
/// The tuning exemplar {type 0x6534284a, group 0x29b6c670, instance 1} (`ReadTuningParameters`:
/// `l40.f0 = 0x29b6c6706534284a`, `l40.f8 = 1`).
pub const TUNING_KEY: (u32, u32, u32) = (0x6534_284a, 0x29b6_c670, 1);
/// Property id of the lava production-rate curve, read when loading tuning parameters.
pub const PROP_LAVA_CURVE_PRODUCTION_RATE: u32 = 0xea4b_c6e4;
pub const PROP_LAVA_CURVE_SOLIDIFICATION_RATE: u32 = 0x4a4b_c714;
pub const PROP_TOTAL_LAVA_TIME_IN_SECS: u32 = 0x0a4b_c742;
pub const PROP_SCALE_INTENSITY_OF_PRODUCTION: u32 = 0xaa4b_c72a;
pub const PROP_LAVA_ORIFICE_RADIUS: u32 = 0x0a4b_c752;
pub const PROP_LAVA_SHOULD_FLOW: u32 = 0x6a4b_c8ed;

/// Phase reported for each lava state 0..=4, as used by `get_phase`.
pub const PHASE_BY_STATE: [i32; 5] = [0, 2, 1, 1, 3];

thread_local! {
    /// Set once the shared static state has been initialised.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
    /// Whether lava is allowed to flow.
    pub static LAVA_SHOULD_FLOW: Cell<bool> = const { Cell::new(false) };

}

use crate::disaster_layer::sl_atm;

/// Volcano state values. `set_state` and the `state != 5` check in `do_animation_tick` use these.
type State = DisasterInstanceVolcano_eState;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

use framework::x86::cvttss2si as cvttss2si32;

/// Transform for the particle effect: the first two fields are 1, rotation is identity (1.0 with zeroed upper lanes, stored three times), translation is (x, altitude, z), and a trailing field is 1.0.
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

use av_iface::get_property_value as prop_u32;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_bool;
use framework::cast::*;

/// Fills a response curve from a property's float array, read as `count >> 1` (x, y) pairs. A missing property returns false.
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

/// The volcano disaster instance. It implements the base disaster instance interface, the
/// volcano instance interface and the message target interface.
pub struct DisasterInstanceVolcano {
    /// Self handle: `as_target`, `me_instance`, `shutdown`, `end_deformation` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// Reference count. Its last release runs the destructor (shutdown first when started).
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data state (flags, state value, location, timing).
    st: RefCell<VolcanoState>,
    /// The volcano manager object. `GetManager` gives the manager's interface.
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// The terrain, from `spCity->GetTerrain()`.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The effects manager, from `spCity->GetEffectsManager()`.
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The kept "`volcano_control`" effect.
    pub control_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The volcano lava object.
    pub lava: RefCell<Option<Rc<dyn VolcanoLavaInterface>>>,
}

/// Plain-data state of [`DisasterInstanceVolcano`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolcanoState {
    /// The cell (x, z); (-1, -1) from `CreateVolcanoInstance`.
    pub location: (i32, i32),
    pub initialized: bool,
    /// Current volcano state, stored as an enum value.
    pub state: u32,
    /// The location as floats (a 2D vector).
    pub position: [f32; 2],
    /// Whether the lava is flowing.
    pub lava_flowing: bool,
    /// Whether the deformation (control effect) started.
    pub deforming: bool,
    /// Set when state 7 was set (the end was asked for).
    pub end_requested: bool,
    /// Whether the lava already ran and ended.
    pub lava_done: bool,
    /// Whether the location is registered with the layer.
    pub location_registered: bool,
    /// Time since the lava started, in microseconds.
    pub lava_time: u32,
}

impl Default for VolcanoState {
    fn default() -> Self {
        Self {
            location: (-1, -1),
            initialized: false,
            state: 0,
            position: [0.0, 0.0],
            lava_flowing: false,
            deforming: false,
            end_requested: false,
            lava_done: false,
            location_registered: false,
            lava_time: 0,
        }
    }
}

impl DisasterInstanceVolcano {
    /// Builds a new instance: refcount 1, location (-1, -1), flags, state and pointers zeroed, lava handle empty. The field that `init` sets starts at 0 here.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(VolcanoState::default()),
            manager: RefCell::new(None),
            terrain: RefCell::new(None),
            effects_manager: RefCell::new(None),
            control_effect: RefCell::new(None),
            lava: RefCell::new(None),
        })
    }

    /// The low 32 bits of `this` (`SetFinishNotifyMessage` gets `movl %ebx, %edx`).
    fn this_ptr32(&self) -> u32 {
        (std::ptr::from_ref::<Self>(self) as usize).trunc::<u32>()
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn me_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    /// Returns this instance as an `DisasterInstance`.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me_instance()
    }

    /// Volcano instances report no damaged occupants, so this is always 0.
    pub fn get_damaged_occupants_count(&self) -> i32 {
        0
    }

    /// Always returns false and leaves the outputs untouched.
    pub fn get_location(&self, _x: &mut i32, _z: &mut i32) -> bool {
        false
    }

    /// Returns the current state.
    pub fn get_state(&self) -> u32 {
        self.st.borrow().state
    }

    /// Returns the volcano disaster id, `0xc4c90997`.
    pub fn get_id(&self) -> i32 {
        DISASTER_VOLCANO_ID.cast_signed()
    }

    /// Returns the manager for this instance, or `None`.
    pub fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone()
    }

    /// Maps the state through `PHASE_BY_STATE` for states 0..=4. Any other value, including negative ones, gives 2.
    pub fn get_phase(&self) -> i32 {
        let s = i64::from(self.st.borrow().state.cast_signed()).cast_unsigned();
        if s <= 4 { PHASE_BY_STATE[s.wrap::<usize>()] } else { 2 }
    }

    /// Destructor: calls `shutdown` if the instance was initialised.
    pub fn drop_d2(&self) {
        if self.st.borrow().initialized {
            DisasterInstanceVolcano::shutdown(self);
        }
    }

    /// Ends the lava flow. If lava is flowing, shuts down the lava object and releases it, clears the production flag and sets a second flag, then releases this instance's reference. If the location is registered, tells the layer the disaster has ended and unregisters this instance's locations (skipped when there is no layer), then clears the registered flag.
    /// The lava handle is set to `None` once released, so a later lava-height query returns 0.0 rather than touching freed memory.
    pub fn end_volcano_lava(&self) {
        if self.st.borrow().lava_flowing {
            let lava = self.lava.borrow_mut().take().expect("EndVolcanoLava: null cSTEVolcanoLava (+0x70)");
            lava.shutdown();
            drop(lava);
            self.st.borrow_mut().lava_flowing = false;
            self.st.borrow_mut().lava_done = true;
            framework::refcount::release(self);
        }
        if !self.st.borrow().location_registered {
            return;
        }
        let city = ctx().city();
        if let Some(layer) = city.get_disaster_layer() {
            layer.disaster_has_ended();
            layer.unregister_disaster_locations(self.me_instance().as_ref());
        }
        self.st.borrow_mut().location_registered = false;
    }

    /// Runs once; later calls return false. Removes the tickable registration, stops and releases the control effect if deforming, removes the notification, ends the lava if flowing or located, removes this from the manager's list, releases and clears the terrain, manager and effects references, then releases itself. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let keep = self.me.upgrade();
        self.st.borrow_mut().initialized = false;
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.remove_tickable_object(Some(&t), VOLCANO_TICK_PRIORITY);
        }
        if self.st.borrow().deforming {
            // The original keeps `control_effect` (dangling); nothing reads it before
            // StartDeformation
            // writes it again.
            let fx = self.control_effect.borrow_mut().take();
            if let Some(fx) = fx {
                fx.stop(VisualEffectTransitionType(1));
                drop(fx);
            }
            self.st.borrow_mut().deforming = false;
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.as_target()) {
            ms2.unsubscribe::<msg::VolcanoEffectDone>(&t);
        }
        if self.st.borrow().lava_flowing || self.st.borrow().location_registered {
            self.end_volcano_lava();
        }
        if let Some(m) = self.get_manager() {
            m.remove_instance_from_list(self.me_instance().as_ref());
        }
        let t = self.terrain.borrow_mut().take();
        drop(t);
        let m = self.manager.borrow_mut().take();
        drop(m);
        let e = self.effects_manager.borrow_mut().take();
        drop(e);
        framework::refcount::release(self);
        drop(keep);
        true
    }

    /// While lava flows, advances the elapsed time by `dt` and computes t as elapsed / 1,000,000. Once t passes the total lava time, ends the lava and moves to state 8 (if the second flag is set) or 3. In state 5, production is curve(t / total) × intensity scale / 100000 and solidification is curve(t / total) / 100000, both 0 when there is no production curve.
    pub fn do_animation_tick(&self, dt: u32) {
        if !LAVA_SHOULD_FLOW.get() || !self.st.borrow().lava_flowing {
            return;
        }
        let t = dt.wrapping_add(self.st.borrow().lava_time);
        self.st.borrow_mut().lava_time = t;
        let secs = t.to_f32_lossy() / 1_000_000.0f32;
        let total = THREAD_STATE.with(|tls| tls.total_lava_time_in_secs.get());
        if secs > total {
            self.end_volcano_lava();
            let s = if self.st.borrow().end_requested { State::END } else { State::DEFORMATION_START };
            self.set_state(s);
            return;
        }
        if self.st.borrow().state != State::LAVA_PRODUCTION.0 {
            return;
        }
        let (prod, solid) = THREAD_STATE.with(|tls| {
            let p = &tls.production_rate_curve;
            let p = p.borrow();
            let p = p.as_ref().expect("mpVolcanoLavaCurveProductionRate null");
            if p.is_empty() {
                return (0.0f32, 0.0f32);
            }
            let prod = p.get_output_value(secs / total)
                * THREAD_STATE.with(|tls| tls.scale_intensity_of_production.get())
                / 100_000.0f32;
            let total = THREAD_STATE.with(|tls| tls.total_lava_time_in_secs.get());
            let out = THREAD_STATE.with(|tls| {
                let s = &tls.solidification_rate_curve;
                s.borrow().as_ref().expect("mpVolcanoLavaCurveSolidifcationRate null").get_output_value(secs / total)
            });
            (prod, out / 100_000.0f32)
        });
        let lava = self.lava.borrow().clone().expect("DoAnimationTick: null cSTEVolcanoLava (+0x70)");
        lava.set_lava_production_rate(prod);
        lava.set_solidification_rate(solid);
    }

    /// With lava allowed and not already flowing: creates the lava terrain object, stores and initialises it, and takes a reference to it, with the instance also gaining a reference. Both rates are set to 0.
    pub fn initialize_volcano_lava(&self) {
        if !LAVA_SHOULD_FLOW.get() || self.st.borrow().lava_flowing {
            return;
        }
        let lava: Rc<dyn VolcanoLavaInterface> = VolcanoLava::new();
        *self.lava.borrow_mut() = Some(lava.clone());
        lava.init();
        framework::refcount::add_ref(self);
        lava.set_lava_production_rate(0.0);
        lava.set_solidification_rate(0.0);
    }

    /// With lava allowed and not flowing: resets elapsed time to 0, starts lava flow at the location and orifice radius (as floats) with the flag true, and sets the production flag.
    pub fn start_lava_production(&self) {
        if !LAVA_SHOULD_FLOW.get() || self.st.borrow().lava_flowing {
            return;
        }
        self.st.borrow_mut().lava_time = 0;
        let lava = self.lava.borrow().clone().expect("StartLavaProduction: null cSTEVolcanoLava (+0x70)");
        let (x, z) = self.st.borrow().location;
        lava.start_lava_flow(
            x.to_f32_lossy(),
            z.to_f32_lossy(),
            THREAD_STATE.with(|tls| tls.lava_orifice_radius.get()).to_f32_lossy(),
            true,
        );
        self.st.borrow_mut().lava_flowing = true;
    }

    /// Runs once. Clears both rate curves and returns true.
    pub fn static_shutdown() -> bool {
        if !INITED.get() {
            return true;
        }
        INITED.set(false);
        let p = THREAD_STATE.with(|tls| tls.production_rate_curve.borrow_mut().take());
        drop(p);
        let s = THREAD_STATE.with(|tls| tls.solidification_rate_curve.borrow_mut().take());
        drop(s);
        true
    }

    /// Runs once. Registers `static_shutdown` with the global the game object (without a null check) and creates any missing rate curves.
    pub fn static_init() -> bool {
        if INITED.get() {
            return true;
        }
        INITED.set(true);
        let app = ctx().sc4();
        app.register_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
        THREAD_STATE.with(|tls| {
            let c = &tls.production_rate_curve;
            let missing = c.borrow().is_none();
            if missing {
                *c.borrow_mut() = Some(ResponseCurve::new());
            }
        });
        THREAD_STATE.with(|tls| {
            let c = &tls.solidification_rate_curve;
            let missing = c.borrow().is_none();
            if missing {
                *c.borrow_mut() = Some(ResponseCurve::new());
            }
        });
        true
    }

    /// Reads tuning parameters from the resource manager's exemplar (if present): the two rate curves, total lava time, production scale, orifice radius, and the lava-should-flow flag. That flag is cleared, then re-read from the property's first byte when the property exists.
    pub fn read_tuning_parameters() {
        let key = PersistResourceKey { type_id: TUNING_KEY.0, group_id: TUNING_KEY.1, instance_id: TUNING_KEY.2 };
        let Some(ex) = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &key) else { return };
        let h = ex.as_isc_property_holder().expect("ReadTuningParameters: exemplar without property holder");
        let p = h.get_property(PROP_LAVA_CURVE_PRODUCTION_RATE);
        THREAD_STATE.with(|tls| {
            let c = &tls.production_rate_curve;
            let mut c = c.borrow_mut();
            set_curve_from_property(c.as_mut().expect("mpVolcanoLavaCurveProductionRate null"), p.as_deref())
        });
        let p = h.get_property(PROP_LAVA_CURVE_SOLIDIFICATION_RATE);
        THREAD_STATE.with(|tls| {
            let c = &tls.solidification_rate_curve;
            let mut c = c.borrow_mut();
            set_curve_from_property(c.as_mut().expect("mpVolcanoLavaCurveSolidifcationRate null"), p.as_deref())
        });
        let mut f = THREAD_STATE.with(|tls| tls.total_lava_time_in_secs.get());
        if prop_f32(&*h, PROP_TOTAL_LAVA_TIME_IN_SECS, &mut f) {
            THREAD_STATE.with(|tls| tls.total_lava_time_in_secs.set(f));
        }
        let mut f = THREAD_STATE.with(|tls| tls.scale_intensity_of_production.get());
        if prop_f32(&*h, PROP_SCALE_INTENSITY_OF_PRODUCTION, &mut f) {
            THREAD_STATE.with(|tls| tls.scale_intensity_of_production.set(f));
        }
        let mut u = THREAD_STATE.with(|tls| tls.lava_orifice_radius.get());
        if prop_u32(&*h, PROP_LAVA_ORIFICE_RADIUS, &mut u) {
            THREAD_STATE.with(|tls| tls.lava_orifice_radius.set(u));
        }
        let mut b = LAVA_SHOULD_FLOW.get();
        if prop_bool(&*h, PROP_LAVA_SHOULD_FLOW, &mut b) {
            LAVA_SHOULD_FLOW.set(b);
        }
        LAVA_SHOULD_FLOW.set(false);
        if let Some(p) = h.get_property(PROP_LAVA_SHOULD_FLOW) {
            let v = p.get_property_value();
            LAVA_SHOULD_FLOW.set(v.as_bool_2());
        }
    }

    /// Initialises once: sets the initialised flag, runs static init, caches the terrain and manager handles, registers the notification, clamps the location to the map (negative to 0, past Size − 1 to Size − 1), reads tuning parameters, resets elapsed time, registers the tickable object, stores the location as floats, sets state 1, registers the location cell with the layer, reports the disaster begun and marks the location registered. Returns true.
    pub fn init(&self) -> bool {
        self.st.borrow_mut().initialized = true;
        Self::static_init();
        let city = ctx().city();
        *self.terrain.borrow_mut() = city.get_terrain();
        let layer = city.get_disaster_layer().expect("cSC4DisasterInstanceVolcano::Init: null disaster layer");
        if let Some(m) = layer.get_disaster_manager(DISASTER_VOLCANO_ID) {
            *self.manager.borrow_mut() = Some(m);
        }
        *self.effects_manager.borrow_mut() = city.get_effects_manager();
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.as_target()) {
            ms2.subscribe::<msg::VolcanoEffectDone>(&t);
        }
        let (x, z) = self.st.borrow().location;
        let x = if x < 0 {
            0
        } else if x.to_f32_lossy() > city.size_x() + -1.0f32 {
            cvttss2si32(city.size_x() + -1.0f32)
        } else {
            x
        };
        self.st.borrow_mut().location = (x, z);
        let z = if z < 0 {
            0
        } else if z.to_f32_lossy() > city.size_z() + -1.0f32 {
            cvttss2si32(city.size_z() + -1.0f32)
        } else {
            z
        };
        self.st.borrow_mut().location = (x, z);
        Self::read_tuning_parameters();
        self.st.borrow_mut().lava_time = 0;
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.add_tickable_object(Some(&t), VOLCANO_TICK_PRIORITY);
        }
        self.st.borrow_mut().position = [x.to_f32_lossy(), z.to_f32_lossy()];
        self.set_state(State::STATE_1);
        let (mut cx, mut cz) = (0i32, 0i32);
        let pos = self.st.borrow().position;
        city.position_to_cell(pos[0], pos[1], &mut cx, &mut cz);
        let me = self.me_instance();
        layer.register_disaster_location(me.as_ref(), cx, cz, None, 0, false);
        layer.disaster_has_begun(me.as_ref());
        self.st.borrow_mut().location_registered = true;
        true
    }

    /// Clears the output, then asks the effects manager to create a visual effect by name. On success it sets the finish notification to this instance's low 32 bits, sets the source transform to (x, terrain altitude, z), and starts it. Without `keep`, the effect is released and the output cleared. Nothing reads the result.
    pub fn create_particle_effect(
        &self,
        name: &str,
        pos: [f32; 2],
        keep: bool,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) {
        *out = None;
        let em = self.effects_manager.borrow().clone().expect("CreateParticleEffect: null effects manager (+0x48)");
        if !em.create_visual_effect_by_name(name, out) {
            return;
        }
        let fx = out.clone().expect("CreateParticleEffect: null effect");
        fx.set_finish_notify_message(MSG_VOLCANO_EFFECT_DONE, self.this_ptr32());
        let (x, z) = (pos[0], pos[1]);
        let terrain = self.terrain.borrow().clone().expect("CreateParticleEffect: null terrain (+0x40)");
        let alt = terrain.get_altitude(x, z);
        fx.set_source_transform(&transform_at(x, alt, z));
        fx.start(VisualEffectTransitionType(0));
        drop(fx);
        if keep {
            return;
        }
        *out = None;
    }

    /// Stores the location, then registers its cell (computed from the point as floats) with the layer, without a null check. Returns true.
    pub fn set_location(&self, x: i32, z: i32) -> bool {
        self.st.borrow_mut().location = (x, z);
        let city = ctx().city();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(x.to_f32_lossy(), z.to_f32_lossy(), &mut cx, &mut cz);
        let layer = city.get_disaster_layer().expect("SetLocation: null disaster layer");
        layer.register_disaster_location(self.me_instance().as_ref(), cx, cz, None, 0, false);
        true
    }

    /// Setting the same state again returns false. Otherwise the state is stored and its transition runs: state 3 starts deformation and, if lava is allowed and neither done nor flowing, initialises lava and moves to state 5; state 5 starts lava production when lava is allowed and not flowing; state 7 sets a flag and moves to state 5 while lava flows, otherwise to state 8; state 8 ends lava (when allowed) and ends deformation. Returns true.
    pub fn set_state(&self, s: State) -> bool {
        if self.st.borrow().state == s.0 {
            return false;
        }
        self.st.borrow_mut().state = s.0;
        match s {
            State::DEFORMATION_START => {
                self.start_deformation();
                if !LAVA_SHOULD_FLOW.get() || self.st.borrow().lava_done || self.st.borrow().lava_flowing {
                    return true;
                }
                self.initialize_volcano_lava();
                self.set_state(State::LAVA_PRODUCTION);
            }
            State::LAVA_PRODUCTION => {
                if LAVA_SHOULD_FLOW.get() && !self.st.borrow().lava_flowing {
                    self.start_lava_production();
                }
            }
            State::STATE_7 => {
                self.st.borrow_mut().end_requested = true;
                if !LAVA_SHOULD_FLOW.get() || !self.st.borrow().lava_flowing {
                    self.set_state(State::END);
                } else {
                    self.set_state(State::LAVA_PRODUCTION);
                }
            }
            State::END => {
                if LAVA_SHOULD_FLOW.get() {
                    self.end_volcano_lava();
                }
                self.end_deformation();
            }
            _ => {}
        }
        true
    }

    /// Runs only once. The kept `volcano_control` effect is moved into the active deformation slot.
    pub fn start_deformation(&self) {
        if self.st.borrow().deforming {
            return;
        }
        let mut out = None;
        let position = self.st.borrow().position;
        self.create_particle_effect("volcano_control", position, true, &mut out);
        *self.control_effect.borrow_mut() = out;
        self.st.borrow_mut().deforming = true;
    }

    /// Unless lava is flowing, holds a reference, removes this instance from the manager's instance list (the manager is assumed to exist, with no null check), shuts down, then releases the reference.
    pub fn end_deformation(&self) {
        if self.st.borrow().lava_flowing {
            return;
        }
        let keep = self.me.upgrade();
        framework::refcount::add_ref(self); // Increments the reference count.
        let mgr = self.manager.borrow().clone().expect("EndDeformation: null manager (+0x38)");
        mgr.remove_instance_from_list(self.me_instance().as_ref());
        DisasterInstanceVolcano::shutdown(self);
        framework::refcount::release(self); // Decrements the reference count.
        drop(keep);
    }

    /// Returns the lava height at the given city cell by delegating to the lava object as a tail call. Returns 0.0 when there is no lava.
    pub fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        let lava = self.lava.borrow().clone();
        match lava {
            Some(l) => l.get_lava_height_by_city_cell(x, z),
            None => 0.0,
        }
    }

    /// Handles the control effect's finish message (`0xca493c1d`) whose first data word is this instance by setting state 7. The animation tick message runs the animation tick with its second data word. Returns true.
    /// Deliberate divergence: when the effect is created, its finish notification carries this instance's pointer truncated to 32 bits. Comparing that against the full 64-bit pointer never matches, so the volcano would never reach state 7, never end, and would block the next one. The comparison therefore uses the low 32 bits of both values, unconditionally, including in deterministic mode.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            // Data slot 2 (`get_data(2)`) holds the elapsed milliseconds: AnimationTick's catalog
            // type has no data2 yet
            msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
            // the low 32 bits against `this`'s low 32 bits (see the divergence above)
            msg::VolcanoEffectDone(m) if m.instance == self.this_ptr32() => {
                self.set_state(State::STATE_7);
            }
            _ => {}
        });
        true
    }
}

/// Shutdown callback in the form the app's shutdown-callback registration expects: a plain `bool` function taking an opaque pointer.
fn static_shutdown_callback(_: *mut std::ffi::c_void) -> bool {
    DisasterInstanceVolcano::static_shutdown()
}

impl Object for DisasterInstanceVolcano {
    // Interface lookup answers `0x29b5ab88` with the reference-counted secondary interface and `0x22223ba4` with this object. Any other IID returns no interface.
    // Release follows the base unknown-object pattern on the reference count. When the count is below 2 the object is destroyed, and its shutdown runs if it was started.
    // Interface boilerplate generated by `tools/sc4skel.py --faces`.
    framework::interfaces! { DisasterInstanceVolcano [ref_count => DisasterInstanceVolcano::drop_d2] {
        dyn DisasterInstance,
        dyn DisasterInstanceVolcanoInterface,
    } }
}

impl DisasterInstance for DisasterInstanceVolcano {
    fn as_volcano_instance(&self) -> Option<Rc<dyn DisasterInstanceVolcanoInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DisasterInstanceVolcanoInterface>)
    }
    fn shutdown(&self) -> bool {
        DisasterInstanceVolcano::shutdown(self)
    }
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        DisasterInstanceVolcano::get_manager(self)
    }
    fn get_id(&self) -> i32 {
        DisasterInstanceVolcano::get_id(self)
    }
    fn get_location(&self, x: &mut i32, z: &mut i32) -> bool {
        DisasterInstanceVolcano::get_location(self, x, z)
    }
    fn get_phase(&self) -> i32 {
        DisasterInstanceVolcano::get_phase(self)
    }
}

impl DisasterInstanceVolcanoInterface for DisasterInstanceVolcano {
    fn as_disaster_instance_const(&self) -> Option<Rc<dyn DisasterInstance>> {
        DisasterInstanceVolcano::as_disaster_instance(self)
    }
    fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        DisasterInstanceVolcano::as_disaster_instance(self)
    }
    fn set_location(&self, rz_point: &IntPoint) -> bool {
        DisasterInstanceVolcano::set_location(self, rz_point.x, rz_point.y)
    }
    fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        DisasterInstanceVolcano::get_lava_height_by_city_cell(self, x, z)
    }
    fn get_state(&self) -> DisasterInstanceVolcano_eState {
        DisasterInstanceVolcano_eState(DisasterInstanceVolcano::get_state(self))
    }
    fn set_state(&self, state: DisasterInstanceVolcano_eState) -> bool {
        DisasterInstanceVolcano::set_state(self, state)
    }
}

impl MessageTarget2Interface for DisasterInstanceVolcano {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

/// The volcano disaster manager. It extends the base disaster manager and implements the
/// volcano manager interface.
pub struct DisasterManagerVolcano {
    /// Self handle: `as_isc4_disaster_manager` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The base disaster manager.
    pub base: DisasterManager,
}

impl DisasterManagerVolcano {
    /// Factory constructor that returns a shared, reference-counted instance and sets up its interface tables.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new() })
    }

    /// Destroys the instance by resetting its interface tables, then running the base manager's destructor logic.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Delegates to the base manager's initialisation.
    pub fn init(&self) -> bool {
        self.base.init()
    }

    /// Delegates to the base manager's shutdown.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }

    /// Returns the manager's base-interface view, stored in its interface slot.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Returns the manager's type ID, `0xc4c90997`.
    pub fn get_id(&self) -> i32 {
        DISASTER_VOLCANO_ID.cast_signed()
    }

    /// Reads the message type, then returns true.
    pub fn on_standard_message(&self, msg: &MessageRef) -> bool {
        let _ = msg.get_type();
        true
    }

    /// Creates a new instance (128 bytes, reference count 1, location (-1, -1)), adds it to the instance list, and returns it through its base interface. This never fails.
    pub fn create_volcano_instance(&self) -> Rc<dyn DisasterInstanceVolcanoInterface> {
        let inst = DisasterInstanceVolcano::new();
        let as_inst: Rc<dyn DisasterInstance> = inst.clone();
        self.base.add_instance_to_list(Some(&as_inst));
        inst
    }

    /// If an instance is already in the list, returns none. Otherwise creates a new instance, adds it to the list a second time, sets its location to (x, z), initialises it and sets state 3, then returns it.
    pub fn attempt_disaster_start_at(&self, x: i32, z: i32) -> Option<Rc<DisasterInstanceVolcano>> {
        if !self.base.instances.borrow().is_empty() {
            return None;
        }
        let inst = DisasterInstanceVolcano::new();
        let as_inst: Rc<dyn DisasterInstance> = inst.clone();
        self.base.add_instance_to_list(Some(&as_inst));
        self.base.add_instance_to_list(Some(&as_inst));
        inst.set_location(x, z);
        inst.init();
        inst.set_state(State::DEFORMATION_START);
        Some(inst)
    }

    /// Picks a random cell using a generator seeded from the time and clock: x in 0..cell count X and z in 0..cell count Z. Then attempts a start at that cell and returns whether it succeeded.
    pub fn attempt_disaster_start(&self) -> bool {
        let mut rng = Random::new(u32::MAX);
        let city = ctx().city();
        let x = rng.random_sint32_range_uniform(0, city.cell_count_x());
        let z = rng.random_sint32_range_uniform(0, city.cell_count_z());
        self.attempt_disaster_start_at(x, z).is_some()
    }

    /// Asks the instance at the front of the list for the lava height at the cell. Returns 0.0 if the list is empty or the instance does not support the volcano interface.
    pub fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        let front = self.base.instances.borrow().first().cloned();
        let Some(front) = front else { return 0.0 };
        let Some(v) = front.as_volcano_instance() else { return 0.0 };
        framework::refcount::add_ref(&*v); // Increments the reference count.
        let h = v.get_lava_height_by_city_cell(x, z);
        framework::refcount::release(&*v); // Decrements the reference count.
        h
    }
}

impl Object for DisasterManagerVolcano {
    // Interface lookup answers IID `0xa9b5ab9e` with this manager's secondary interface and defers any other IID to the base manager's lookup. AddRef and Release are the default unknown-object versions with no side effects.
    // Interface boilerplate generated by `tools/sc4skel.py --faces`.
    framework::interfaces! { DisasterManagerVolcano {
        dyn DisasterManagerVolcanoInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerVolcano {
    fn as_volcano_manager(&self) -> Option<Rc<dyn DisasterManagerVolcanoInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DisasterManagerVolcanoInterface>)
    }
    fn init(&self) -> bool {
        DisasterManagerVolcano::init(self)
    }
    fn shutdown(&self) -> bool {
        DisasterManagerVolcano::shutdown(self)
    }
    fn get_id(&self) -> i32 {
        DisasterManagerVolcano::get_id(self)
    }
    fn attempt_disaster_start(&self) -> bool {
        DisasterManagerVolcano::attempt_disaster_start(self)
    }
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        DisasterManagerVolcano::attempt_disaster_start_at(self, x, z).is_some()
    }
    framework::delegate! { to self.base;
        fn add_instance_to_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>);
        fn remove_instance_from_list(&self, instance: Option<&Rc<dyn DisasterInstance>>) -> bool;
        fn get_active_instance_count(&self) -> i32;
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl DisasterManagerVolcanoInterface for DisasterManagerVolcano {
    fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        DisasterManagerVolcano::as_disaster_manager(self)
    }
    fn create_volcano_instance(&self) -> Option<Rc<dyn DisasterInstanceVolcanoInterface>> {
        Some(DisasterManagerVolcano::create_volcano_instance(self))
    }
    fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        DisasterManagerVolcano::get_lava_height_by_city_cell(self, x, z)
    }
}

impl MessageTarget2Interface for DisasterManagerVolcano {
    /// Delegates to the base manager's message handling, which dispatches standard messages to this class's handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod tests_effect_done {
    use super::*;
    use framework::message2::{Message2 as _, StandardMessage};

    /// The control effect's finish message (`0xca493c1d`) carrying this instance's pointer truncated to 32 bits sets state 7. Another instance's message is ignored.
    /// The comparison uses the low 32 bits of the pointer (see `do_message_impl`). Without it the volcano never ends.
    #[test]
    fn finish_message_with_the_32_bit_this_reaches_state_7() {
        let v = DisasterInstanceVolcano::new();
        // Lava flowing: STATE_7 then goes back to LAVA_PRODUCTION without the manager (END needs
        // it), so the transition is seen on `end_requested`.
        LAVA_SHOULD_FLOW.set(true);
        v.st.borrow_mut().lava_flowing = true;
        let send = |data1: u32| {
            let m = StandardMessage::with_type(MSG_VOLCANO_EFFECT_DONE);
            m.set_data(1, u64::from(data1));
            let m: MessageRef = m;
            assert!(v.do_message_impl(&m));
        };
        send(v.this_ptr32().wrapping_add(8));
        assert!(!v.st.borrow().end_requested, "another instance's message");
        send(v.this_ptr32());
        assert!(v.st.borrow().end_requested, "SetState(7) ran");
        assert_eq!(v.st.borrow().state, State::LAVA_PRODUCTION.0);
        LAVA_SHOULD_FLOW.set(false);
    }
}

#[cfg(test)]
mod tests_last_release {
    use super::*;

    /// Release on the volcano instance is the base unknown-object release. A count of 2 or more is only decremented. Below 2 the deleting destructor runs, which calls Shutdown when the shutdown flag is set.
    #[test]
    fn last_release_runs_shutdown_of_a_started_instance() {
        let v = DisasterInstanceVolcano::new();
        v.st.borrow_mut().initialized = true;
        assert_eq!(framework::refcount::add_ref(&*v), 1); // Adding a reference reports a count of 1.
        assert_eq!(framework::refcount::add_ref(&*v), 2); // Adding a reference reports a count of 2.
        assert_eq!(framework::refcount::release(&*v), 1); // Releasing a reference reports a count of 1.
        assert!(v.st.borrow().initialized, "a Release that is not the last has no side effect");
        framework::refcount::release(&*v); // Releases the reference.
        assert!(!v.st.borrow().initialized, "the destructor's Shutdown cleared +0x2c");
    }

    /// The destructor's test of whether the instance started: an instance that never started is
    /// released without shutdown.
    #[test]
    fn last_release_of_an_unstarted_instance_does_nothing_else() {
        let v = DisasterInstanceVolcano::new();
        framework::refcount::add_ref(&*v);
        assert_eq!(framework::refcount::release(&*v), 0);
        assert!(!v.st.borrow().initialized);
    }
}

#[cfg(test)]
mod tests_plain_state {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// The plain state is `Send + Sync`: it never holds a COM handle.
    #[test]
    fn volcano_state_is_send_and_sync() {
        assert_send_sync::<VolcanoState>();
    }

    /// A new instance starts at the constructor's values: location (-1, -1), state 0, every flag clear.
    #[test]
    fn default_state_matches_the_constructor() {
        let v = DisasterInstanceVolcano::new();
        let st = *v.st.borrow();
        assert_eq!(st, VolcanoState::default());
        assert_eq!(st.location, (-1, -1));
        assert_eq!(st.state, 0);
        assert!(!st.initialized && !st.lava_flowing && !st.deforming && !st.lava_done);
    }

    /// Accessors can be nested in one statement without a borrow panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let v = DisasterInstanceVolcano::new();
        v.st.borrow_mut().location = (3, 4);
        v.st.borrow_mut().position = [3.0, 4.0];
        let t = v.st.borrow().lava_time.wrapping_add(7);
        v.st.borrow_mut().lava_time = t;
        assert_eq!(v.st.borrow().location, (3, 4));
        assert_eq!(v.st.borrow().position, [3.0, 4.0]);
        assert_eq!(v.st.borrow().lava_time, 7);
    }
}

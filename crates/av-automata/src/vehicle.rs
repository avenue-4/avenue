//! Vehicle: the struct (the members past the traffic-automaton base), the trait of the class methods, and the functions up to `show_motion_blur`.
//! Base-class calls not yet ported are local stand-ins that panic with `todo!` (at the top of this file); swap them when the base is ported.
//! Shutdown, start-trip and auxiliary-model loading are implemented in those stand-ins.
//! `safe_distance_from` and `find_back_from` hold the arithmetic of the safe-distance and back-position calculations on their own, checked against recorded reference values on buffers, because no `VehicleClass` object can be built yet (its base constructors are not ported).

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::*;
use framework::string::EngineString;

use crate::automata::{K_UNINIT_3D_VECTOR, tween_set_desired, with_s_random, with_tuning_params};
use crate::traffic_automata::{
    TrafficAutomataManagerOps, TrafficAutomaton, TrafficAutomatonClass, traffic_automaton_qi_is_this,
};

/// The vehicle's class ID and the interface ID that `query_interface` answers with `this`.
pub const IID_VEHICLE: u32 = 0x896e_714a;
/// The occupant type stored by the constructor.
pub const VEHICLE_OCCUPANT_TYPE: u32 = 0xc7cc_75f1;
/// sizeof(Vehicle) (1064): the size operator new/delete send to the sVehicleAllocator pool.
pub const SIZEOF_VEHICLE: usize = 0x428;
/// Orientation epsilon of the traffic automaton: 1e-5.
pub const KF_AUTOMATON_ORIENTATION_EPSILON: f32 = f32::from_bits(0x3727_c5ac);
/// Maximum stoplight distance of the traffic automaton: 1.0.
pub const KF_MAX_STOPLIGHT_DISTANCE: f32 = 1.0;
/// Speed scale applied in the constructor: 1/3600.
const SPEED_SCALE: f32 = f32::from_bits(0x3991_a2b5);
/// The tolerance of the kUninit3DVector comparisons (0.0001f).
const UNINIT_TOL: f32 = 0.0001;
/// Constants of the safe-distance calculation: 16.0, -1.0, -3.0 and -0.5; this one is the 16.0 default.
const SAFE_DEFAULT: f32 = 16.0;
const SAFE_BACK_PAD: f32 = -1.0;
const SAFE_CENTER_PAD: f32 = -3.0;
const SAFE_LENGTH_SCALE: f32 = -0.5;

thread_local! {
    /// Initial value of the vehicle manager's default-collide flag: true.
    static DEFAULT_COLLIDE: Cell<bool> = const { Cell::new(true) };
    /// Initial value of the vehicle manager's default-headlights flag: false.
    static DEFAULT_HEADLIGHTS: Cell<bool> = const { Cell::new(false) };
}

/// Reads the vehicle manager's default-collide flag, which the manager sets.
pub fn sb_default_collide() -> bool {
    DEFAULT_COLLIDE.with(std::cell::Cell::get)
}
pub fn set_sb_default_collide(b: bool) {
    DEFAULT_COLLIDE.with(|c| c.set(b));
}
/// Reads the vehicle manager's default-headlights flag, which the manager sets.
pub fn sb_default_headlights() -> bool {
    DEFAULT_HEADLIGHTS.with(std::cell::Cell::get)
}
pub fn set_sb_default_headlights(b: bool) {
    DEFAULT_HEADLIGHTS.with(|c| c.set(b));
}

// ---- seams: base functions no sheet has ported yet -------------------------------------------

/// Asks the lighting manager whether lights should be on (its night query), called by `init` without a null check.
fn lighting_manager_lights_on() -> bool {
    ctx().lighting_manager().is_night()
}
/// Shuts down a traffic automaton: if the occupant is initialized, clears its path with `set_path(None, 0, None, false)` and clears the lookahead deque; then runs the base automaton shutdown.
/// Lives here rather than in `traffic_automata.rs`, which belongs to another port; the pedestrian module keeps its own seam.
fn traffic_shutdown(this: &dyn VehicleClass) -> bool {
    let occ = this.as_occupant().expect("cSC4Automaton +0x8");
    if occ.is_initialized() {
        this.set_path(None, 0, None, false);
        this.traffic().clear_lookahead_deque();
    }
    this.automaton().shutdown(this.as_class())
}
/// Starts a trip for an occupant: fetches the occupant's path info (called on `occ` as is, unchecked), then gets the traffic network from the city before checking the path info for null.
/// Looks up the path for the key; if `b` is set and there is no path, asks for the best path for the key's type (bits 24..27 of the key), passing the current path position, which may rewrite the key.
/// A path with fewer than 2 points fails. Otherwise the path is set on the occupant and the network's lane tick for the occupant is zeroed (stored as u32), using the key from before any rewrite; returns true.
fn traffic_start_trip(
    this: &dyn VehicleClass,
    occ: Option<&Rc<dyn NetworkOccupantInterface>>,
    key: u32,
    b: bool,
) -> bool {
    let pi = occ.expect("StartTrip: null occupant (the original crashes)").get_path_info();
    let mut k = key;
    let net = ctx().city().get_traffic_network();
    let Some(pi) = pi else { return false };
    let ty = (key >> 24) & 0xf;
    let mid = (key >> 8).trunc::<u8>();
    let mut path = pi.get_path_by_key(key, None);
    if b && path.is_none() {
        let pos = this.get_path_pos();
        path = pi.get_best_path(PathInfoPathType(ty), mid, key.trunc::<u8>(), &pos, Some(&mut k), None);
    }
    let Some(path) = path else { return false };
    if path.points.len() < 2 {
        return false;
    }
    this.set_path(occ, k, Some(&path), b);
    let net = net.expect("GetTrafficNetwork (the original does not test)");
    let layer = AutomataManager_PopulateLayer(this.traffic().populate_layer.get());
    let tick = net.get_lane_tick(occ, layer, PathInfoPathType(ty), mid, key.trunc::<u8>());
    // SAFETY: the network map hands out a pointer into its own per-lane tables, as in the original.
    unsafe { *tick = 0 };
    true
}
/// Writes the base layers: the traffic automaton's (its version, the automaton, then its own
/// fields), as every road vehicle is saved.
fn automaton_write(this: &dyn VehicleClass, os: &dyn OStream) -> bool {
    crate::traffic_automata::TrafficAutomaton::write(this.as_traffic_class(), os)
}
/// Reads the base layers written by [`automaton_write`]: the traffic automaton's version, the
/// automaton, then the traffic automaton's own fields.
fn automaton_read(this: &dyn VehicleClass, is: &dyn IStream) -> bool {
    crate::traffic_automata::TrafficAutomaton::read(this.as_traffic_class(), is)
}
/// Updates the ghost model through the trait: the default from the automaton base, since nothing in the hierarchy overrides it. Called from the vehicle's animation tick.
fn update_ghost_model(this: &dyn VehicleClass) {
    this.update_ghost_model();
}

/// Reads a property's value as a resource key: returns false if the property is absent; otherwise copies the three u32 values behind the reference (type, group, instance) without checking, and returns true.
pub(crate) fn prop_value_key(h: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    let r = v.uint32_values();
    // A short array reads as 0.
    out.type_id = r.first().copied().unwrap_or_default();
    out.group_id = r.get(1).copied().unwrap_or_default();
    out.instance_id = r.get(2).copied().unwrap_or_default();
    true
}

/// Returns the shared renderer, viewed as an `Render3DInterface`.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// `|v - k| < 0.0001f` for the three components (the kUninit3DVector tests, `andps` abs).
fn is_uninit(v: &Vector3) -> bool {
    let k = K_UNINIT_3D_VECTOR;
    let a = v.x - k[0];
    if !((if a < 0.0 { -a } else { a }) < UNINIT_TOL) {
        return false;
    }
    let b = v.y - k[1];
    if !((if b < 0.0 { -b } else { b }) < UNINIT_TOL) {
        return false;
    }
    let c = v.z - k[2];
    (if c < 0.0 { -c } else { c }) < UNINIT_TOL
}

fn uninit_vector() -> Vector3 {
    Vector3 { x: K_UNINIT_3D_VECTOR[0], y: K_UNINIT_3D_VECTOR[1], z: K_UNINIT_3D_VECTOR[2] }
}

fn v3(v: &Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn same_occupant(a: Option<&Rc<dyn NetworkOccupantInterface>>, b: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
        _ => false,
    }
}

/// The heading the vehicle takes from the path segment `d` (`p[i+1] - p[i]`):
/// the segment normalized (`sqrtf(z² + (x² + y²))`, `1/len` times each), blended as
/// `(2 * dir + prev) * 0.33333334f` unless the previous heading (`prev_orient`)
/// is still kUninit3DVector. `None` when the length is not above kfAutomatonOrientationEpsilon.
fn blended_heading(d: Vector3, prev: Vector3) -> Option<Vector3> {
    let len = ((d.z * d.z) + ((d.x * d.x) + (d.y * d.y))).sqrt();
    if !(len > KF_AUTOMATON_ORIENTATION_EPSILON) {
        return None;
    }
    let inv = 1.0f32 / len;
    let n = Vector3 { x: d.x * inv, y: d.y * inv, z: d.z * inv };
    if is_uninit(&prev) {
        return Some(n);
    }
    const THIRD: f32 = 0.33333334;
    Some(Vector3 {
        x: ((n.x + n.x) + prev.x) * THIRD,
        y: ((n.y + n.y) + prev.y) * THIRD,
        z: ((n.z + n.z) + prev.z) * THIRD,
    })
}

/// Path node in the traffic automaton's deque, 16 bytes, 256 per deque block: field 0 is the network occupant (holds a reference), field 1 is the path key.
#[derive(Clone, Default)]
pub struct PathNode {
    pub occupant: Option<Rc<dyn NetworkOccupantInterface>>,
    pub key: u32,
}

/// The vehicle struct: the traffic-automaton base followed by its own members; total size 0x428 bytes.
pub struct Vehicle {
    /// The traffic automaton base.
    pub base: TrafficAutomaton,
    /// The plain-data members (fade timer, trailer distance, path position, previous heading and
    /// motion blur slot); read and written through the generated accessors.
    pub(crate) st: RefCell<VehicleState>,
    /// The two headlight models, loaded as auxiliary model 1.
    pub headlight_model_a: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    pub headlight_model_b: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// A double-ended queue of path nodes: the path history (read through the path history getter).
    pub path_history: RefCell<VecDeque<PathNode>>,
    /// The four motion blur models.
    pub a400: RefCell<[Option<Rc<dyn ModelInstanceAnimatedInterface>>; 4]>,
}

/// Plain-data state of [`Vehicle`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleState {
    /// The fade timer (seconds): positive counts down to ShowHeadlights(true),
    /// negative counts up to ShowHeadlights(false).
    pub headlight_fade_timer: f32,
    /// The distance the trailer keeps behind (the remainder left by interpolating along the path
    /// when a trip starts).
    pub trailer_distance: f32,
    /// The position on the path; the uninitialised 3D vector at first.
    pub path_pos: Vector3,
    /// The previous heading; the uninitialised 3D vector at first.
    pub prev_orient: Vector3,
    /// The next motion blur slot (used by the motion blur update).
    pub motion_blur_slot: u8,
}

impl Default for VehicleState {
    fn default() -> Self {
        VehicleState {
            headlight_fade_timer: 0.0,
            trailer_distance: 0.0,
            path_pos: uninit_vector(),
            prev_orient: uninit_vector(),
            motion_blur_slot: 0,
        }
    }
}

plain_state_accessors!(Vehicle, st, {
    headlight_fade_timer / put_headlight_fade_timer: f32,
    trailer_distance / put_trailer_distance: f32,
    path_pos / put_path_pos: Vector3,
    prev_orient / put_prev_orient: Vector3,
    motion_blur_slot / put_motion_blur_slot: u8,
});

/// The vehicle methods called on `this` beyond the traffic-automaton trait. Defaults are the vehicle's own implementations; the other modules leave them as `todo!`.
pub trait VehicleClass: TrafficAutomatonClass {
    /// The embedded class.
    fn vehicle(&self) -> &Vehicle;
    /// The object as this trait (for the default bodies).
    fn as_vehicle_class(&self) -> &dyn VehicleClass;
    fn show_headlights(&self, on: bool, fade: bool) {
        Vehicle::show_headlights(self.as_vehicle_class(), on, fade);
    }
    fn show_motion_blur(&self, on: bool) -> bool {
        Vehicle::show_motion_blur(self.as_vehicle_class(), on)
    }
    fn save_path_history(&self, history: &mut VecDeque<PathNode>, max: u8) -> bool {
        Vehicle::save_path_history(self.as_vehicle_class(), history, max)
    }
    fn find_back_position(&self, pos: &Vector3, out: &mut Vector3, dist: f32, history: &VecDeque<PathNode>) -> bool {
        Vehicle::find_back_position(self.as_vehicle_class(), pos, out, dist, history)
    }
    fn do_plummet_tick(&self, dt: f32) -> bool {
        Vehicle::do_plummet_tick(self.as_vehicle_class(), dt)
    }
    fn do_pull_over_tick(&self, dt: f32) -> bool {
        Vehicle::do_pull_over_tick(self.as_vehicle_class(), dt)
    }
    /// No subclass overrides this.
    fn do_player_drive_off_road_tick(
        &self,
        step: f32,
        s: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
        net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        Vehicle::do_player_drive_off_road_tick(self.as_vehicle_class(), step, s, dist, p, net)
    }
    /// No subclass overrides this.
    fn player_drive_lot_intersection(
        &self,
        from: &Vector3,
        to: &Vector3,
        hit: &mut [f32; 2],
        normal: &mut [f32; 2],
    ) -> bool {
        Vehicle::get_player_drive_lot_intersection(self.as_vehicle_class(), from, to, hit, normal)
    }
    /// No subclass overrides this.
    fn do_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool {
        Vehicle::do_collision_check(self.as_vehicle_class(), v, k)
    }
}

impl Vehicle {
    /// Allocating a vehicle of exactly the vehicle size (1064 bytes) comes from the vehicle pool; any other size uses the global allocator.
    /// The port allocates with `Rc`; this only reports which path a given size would take.
    pub fn operator_new_uses_pool(size: usize) -> bool {
        size == SIZEOF_VEHICLE
    }

    /// Freeing a vehicle: a null pointer does nothing (None); exactly 1064 bytes goes back to the pool (true), any other size goes to the global deallocator (false).
    pub fn operator_delete_uses_pool(is_null: bool, size: usize) -> Option<bool> {
        if is_null {
            return None;
        }
        Some(size == SIZEOF_VEHICLE)
    }

    /// Sets the vehicle's own members to their starting values: one field to zero, a block of fields zeroed, the path position and previous heading set to the uninitialised 3D vector, an empty path history, a later block zeroed, and the occupant type stored.
    /// The traffic-automaton base is passed in already built; `construct` runs the remaining setup once the value exists.
    pub fn new(base: TrafficAutomaton) -> Self {
        base.base.occ.set_type(VEHICLE_OCCUPANT_TYPE);
        Vehicle {
            base,
            st: RefCell::new(VehicleState::default()),
            headlight_model_a: RefCell::new(None),
            headlight_model_b: RefCell::new(None),
            path_history: RefCell::new(VecDeque::new()),
            a400: RefCell::new([None, None, None, None]),
        }
    }

    /// Sets the default speed: a random signed 32-bit integer from the tuning-parameter range, scaled by 1/3600; then sets the tween's desired speed to the trait's default speed, with 0 as the extra argument.
    pub fn construct(this: &dyn VehicleClass) {
        let (lo, hi) = with_tuning_params(|p| (p.int_params[1].cast_signed(), p.int_params[2].cast_signed()));
        let r = with_s_random(|r| r.random_sint32_range_uniform(lo, hi));
        let speed = (r.to_f32_lossy()) * SPEED_SCALE;
        this.automaton().put_default_speed(speed);
        let d = this.get_default_speed();
        let mut t = this.automaton().rd(|s| s.speed_tween);
        tween_set_desired(&mut t, d, 0.0);
        this.automaton().put_speed_tween(t);
    }

    /// Returns whether a query for this interface ID is answered by this object itself (the vehicle's own interface); other IDs fall through to the traffic-automaton base's query.
    /// True when the answer is this object's primary interface.
    pub fn query_interface_is_this(iid: u32) -> bool {
        iid == IID_VEHICLE || traffic_automaton_qi_is_this(iid)
    }

    /// Initialises the vehicle: returns true at once if the occupant is already initialized.
    /// Otherwise sets automata flag 8 from the manager's default-collide value, recalculates the path offset, runs the traffic-automaton init, and turns the headlights on (without fade) if the manager's default-headlights flag is set or the lighting manager reports night (the lighting manager is asked first).
    pub fn init(this: &dyn VehicleClass) -> bool {
        if this.automaton().occ.is_initialized() {
            return true;
        }
        this.set_automata_flag(8, sb_default_collide());
        Vehicle::recalculate_path_offset(this);
        let r = TrafficAutomaton::init(this.as_traffic_class());
        let lit = lighting_manager_lights_on();
        if sb_default_headlights() || lit {
            Vehicle::show_headlights(this, true, false);
        }
        r
    }

    /// Recalculates the path offset: a random double from the tuning range, cast to float and stored.
    pub fn recalculate_path_offset(this: &dyn VehicleClass) {
        let (lo, hi) = with_tuning_params(|t| (t.floats_1a4[2], t.floats_1a4[3]));
        let r = with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi)));
        this.traffic().put_path_offset(r.to_f32_lossy());
    }

    /// Updates the motion blur: the blur model at the current slot is loaded from the vehicle's template model the first time, then inserted into the renderer; on later calls it is moved.
    /// It gets a transform: rotation aligning Z with the direction with Y up, the vehicle's position, fixed flags, and unit scale.
    /// Then the four blur models, starting at that slot, get opacity set to min(1, tween value) minus 1/3 for each successive model, not below zero. The slot then advances, wrapping at 4.
    pub fn update_motion_blur(this: &dyn VehicleClass, _dt: f32) {
        let a = this.automaton();
        let v = this.vehicle();
        let mut slot = v.motion_blur_slot();
        let cur = v.a400.borrow()[slot as usize].clone();
        let (model, added) = match cur {
            Some(m) => (Some(m), false),
            None => match animated_model_from_key(&a.rd(|s| s.first_model_key)) {
                Some(m) => {
                    v.a400.borrow_mut()[slot as usize] = Some(m.clone());
                    (Some(m), true)
                }
                None => (None, false),
            },
        };
        if let Some(m) = model {
            let d = a.orientation.get();
            let m9 = ::av_scene3d::utilities::align_z_to_dir_with_y_up(&[d.x, d.y, d.z]);
            let row = |i: usize| Vector3 { x: m9[3 * i], y: m9[3 * i + 1], z: m9[3 * i + 2] };
            let rot = Matrix3 { rows: [row(0), row(1), row(2)] };
            let p = a.position.get();
            let t = Transform { generation: 2, flags: 5, rot, trans_scale: [p.x, p.y, p.z, 1.0] };
            let mi = m.as_model_instance();
            if let Some(mi) = &mi {
                mi.set_transform(&t);
            }
            let r = renderer().expect("SL::spRenderer");
            let mi = m.as_model_instance();
            if added {
                r.insert_model(mi.as_ref());
            } else {
                r.move_model(mi.as_ref());
            }
        }
        let w = crate::automata::tween_value(a.rd(|s| s.opacity_tween));
        let mut o = if 1.0f32 < w { 1.0f32 } else { w };
        for _ in 0..4 {
            let m = v.a400.borrow()[slot as usize].clone();
            if let Some(m) = m {
                m.set_opacity(true, o);
            }
            let n = o + -0.33333334f32;
            slot = if slot == 0 { 3 } else { slot - 1 };
            o = if n > 0.0 { n } else { 0.0 };
        }
        v.put_motion_blur_slot(v.motion_blur_slot().wrapping_add(1) & 3);
    }

    /// Clears motion blur: when a renderer exists, each of the four blur models is removed from it, then all four are released and cleared.
    pub fn clear_motion_blur(&self) {
        let r = renderer();
        for i in 0..4 {
            let m = self.a400.borrow()[i].clone();
            if let Some(m) = m {
                if let Some(r) = &r {
                    r.remove_model(m.as_model_instance().as_ref());
                }
                let old = self.a400.borrow_mut()[i].take();
                drop(old);
            }
        }
    }

    /// Shuts down the base traffic automaton, releases both headlight models, releases every history occupant and clears the history, then clears motion blur. Returns the base's result.
    pub fn shutdown(this: &dyn VehicleClass) -> bool {
        let r = traffic_shutdown(this);
        let v = this.vehicle();
        let a = v.headlight_model_a.borrow_mut().take();
        drop(a);
        let b = v.headlight_model_b.borrow_mut().take();
        drop(b);
        let old: Vec<PathNode> = v.path_history.borrow_mut().drain(..).collect();
        // The write is the point (drops each node's occupant ref); the node itself is never read after.
        #[allow(unused_variables, unused_assignments)]
        for mut n in old {
            n.occupant = None;
        }
        v.clear_motion_blur();
        r
    }

    /// Updates motion blur under the motion-blur automata flag, then runs the base animation tick.
    /// Advances the headlight timer when it is nonzero. A negative timer grows by `dt / 1000`; once it reaches zero it is cleared and the headlights turn off without fading. A positive timer shrinks; once it reaches zero it is cleared and the headlights turn on without fading.
    /// Updates the ghost model last. Returns the base's result.
    pub fn do_animation_tick(this: &dyn VehicleClass, ticks: u32, dt: f32) -> bool {
        if this.automaton().check_automata_flag(0x80000) {
            Vehicle::update_motion_blur(this, dt);
        }
        let r = TrafficAutomaton::do_animation_tick(this.as_traffic_class(), ticks, dt);
        let v = this.vehicle();
        let t = v.headlight_fade_timer();
        let a = if t < 0.0 { -t } else { t };
        if !(a < 0.0001) {
            let step = dt / 1000.0f32;
            if t < 0.0 {
                let n = step + t;
                v.put_headlight_fade_timer(n);
                if n >= 0.0 {
                    v.put_headlight_fade_timer(0.0);
                    this.show_headlights(false, false);
                }
            } else {
                let n = t - step;
                v.put_headlight_fade_timer(n);
                if n <= 0.0 {
                    v.put_headlight_fade_timer(0.0);
                    this.show_headlights(true, false);
                }
            }
        }
        update_ghost_model(this);
        r
    }

    /// Returns the base's result when it is true or there is no state. Otherwise the top state's id selects the tick: 14 runs the plummet tick, 21 runs the pull-over tick, and any other id returns false.
    pub fn do_state_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        let r = TrafficAutomaton::do_state_tick(this.as_traffic_class(), dt);
        if r {
            return r;
        }
        let top = this.automaton().state_stack.borrow().last().cloned();
        let Some(s) = top else { return r };
        let id = s.borrow().base().qword_8.trunc::<u32>();
        match id {
            14 => this.do_plummet_tick(dt),
            21 => this.do_pull_over_tick(dt),
            _ => false,
        }
    }

    /// Calls on `this` go through the trait object, so overrides apply. Speed and radius are read directly.
    pub fn do_path_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        let a = this.automaton();
        let old = a.position.get();
        if let Some(c) = ctx().try_city() {
            let _ = c.get_traffic_network();
        }
        let speed = a.get_current_speed();
        let modifier = this.get_speed_modifier();
        if crate::automata::Automaton::get_special_route_flag(this.as_class())
            && this.traffic().route_info.borrow().is_empty()
            && this.check_automata_flag(32)
        {
            this.handle_reached_route_destination();
            return true;
        }
        let want = (speed * modifier) * dt;
        this.update_collision();
        let safe = this.get_safe_distance();
        let mut limit = safe;
        if safe < 16.0 {
            let leader = a.leader.borrow().clone();
            if let Some(l) = leader {
                let s = l.get_current_speed();
                this.set_speed(s, 0.5);
                limit = safe;
            }
        }
        let step = if want < limit { want } else { limit };
        let mut ret = true;
        if step > 0.0 {
            let v = this.vehicle();
            if is_uninit(&v.path_pos()) {
                v.put_path_pos(a.position.get());
            }
            let mut out = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let start = v.path_pos();
            let points = this.traffic().path.borrow().as_ref().map(|p| p.points.clone());
            let t = this.traffic();
            let mut remaining = v.trailer_distance();
            let ok = t.interpolate_along_path(
                this.as_traffic_class(),
                step,
                &start,
                &mut out,
                Some(&t.path_index),
                points.as_deref(),
                Some(&mut remaining),
            );
            v.put_trailer_distance(remaining);
            if ok {
                let pts = points.expect("cSC4Vehicle::DoPathTick: InterpolateAlongPath true without a path");
                let i = (t.path_index.get() as isize).cast_unsigned();
                let (p1, p0) = (pts[i + 1], pts[i]);
                let d = Vector3 { x: p1.x - p0.x, y: p1.y - p0.y, z: p1.z - p0.z };
                let prev = v.prev_orient();
                let dir = match blended_heading(d, prev) {
                    Some(h) => h,
                    None if is_uninit(&prev) => Vector3 { x: 0.0, y: 0.0, z: 1.0 },
                    None => prev,
                };
                let len = a.rd(|s| s.radius);
                let back = Vector3 {
                    x: out.x - (dir.x * len) * 0.5,
                    y: out.y - (dir.y * len) * 0.5,
                    z: out.z - (dir.z * len) * 0.5,
                };
                a.destination.set(back);
                this.move_to(Some(&v3(&back)), Some(&v3(&dir)));
                v.put_prev_orient(dir);
                v.put_path_pos(out);
                a.set_automata_flag(32, false);
            } else {
                a.set_automata_flag(4, true);
                this.send_callback_msg(4, 0);
            }
        } else {
            this.set_automata_flag(32, true);
            let r = a.get_radius();
            if -r > step && !this.check_automata_flag(64) {
                this.remove(false);
                ret = false;
            }
        }
        let p = a.position.get();
        let (dx, dy, dz) = (p.x - old.x, p.y - old.y, p.z - old.z);
        a.put_actual_speed((((dx * dx) + (dy * dy)) + (dz * dz)).sqrt() / dt);
        ret
    }

    /// Finds the parameters `t` in [0, 1] where the line `p0 + t (p1 - p0)` meets the sphere, solving the quadratic from the discriminant `-4ac + b²`. The first root goes to `out1` and the second to `out2`; if only one root is valid it goes to `out1`. Returns the number of hits (0 to 2).
    pub fn line_intersects_sphere(
        p0: &Vector3,
        p1: &Vector3,
        c: &Vector3,
        r: f32,
        hit1: &mut Vector3,
        hit2: &mut Vector3,
    ) -> u8 {
        let ox = p0.x - c.x;
        let oz = p0.z - c.z;
        let oy = p0.y - c.y;
        let dx = p1.x - p0.x;
        let dz = p1.z - p0.z;
        let dy = p1.y - p0.y;
        let a = (dz * dz) + ((dx * dx) + (dy * dy));
        let h = (oz * dz) + ((ox * dx) + (oy * dy));
        let b = h + h;
        let cc = ((oz * oz) + ((ox * ox) + (oy * oy))) - r * r;
        let disc = ((-4.0f32 * a) * cc) + b * b;
        if !(disc >= 0.0) {
            return 0;
        }
        let s = disc.sqrt();
        let a2 = a + a;
        let t1 = (s - b) / a2;
        let t2 = (-b - s) / a2;
        let mut n = 0u8;
        if (0.0..=1.0).contains(&t1) {
            *hit1 = Vector3 { x: p0.x + dx * t1, y: dy * t1 + p0.y, z: p0.z + dz * t1 };
            n = 1;
        }
        if (0.0..=1.0).contains(&t2) {
            *hit2 = Vector3 { x: dx * t2 + p0.x, y: dy * t2 + p0.y, z: dz * t2 + p0.z };
            if n != 0 {
                return n + 1;
            }
            *hit1 = *hit2;
            return n + 1;
        }
        n
    }

    /// Returns false when the segment is shorter than 0.0001 on every axis.
    /// Otherwise intersects the segment with the sphere. With two hits, the second is preferred when its direction to the center is longer than the orientation epsilon and its dot product with the unit segment direction is at least `min_cos`. Otherwise the first hit is used under the same test.
    pub fn find_path_intersection(
        a: &Vector3,
        b: &Vector3,
        c: &Vector3,
        r: f32,
        out: &mut Vector3,
        min_cos: f32,
    ) -> bool {
        let ex = a.x - b.x;
        if (if ex < 0.0 { -ex } else { ex }) < 0.0001 {
            let ey = a.y - b.y;
            if (if ey < 0.0 { -ey } else { ey }) < 0.0001 {
                let ez = a.z - b.z;
                if (if ez < 0.0 { -ez } else { ez }) < 0.0001 {
                    return false;
                }
            }
        }
        let mut second = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let n = Self::line_intersects_sphere(a, b, c, r, out, &mut second);
        if n == 0 {
            return false;
        }
        let dx = b.x - a.x;
        let dz = b.z - a.z;
        let dy = b.y - a.y;
        let inv = 1.0f32 / (((dx * dx) + (dy * dy)) + (dz * dz)).sqrt();
        let ux = dx * inv;
        let uz = inv * dz;
        let uy = inv * dy;
        let eps = KF_AUTOMATON_ORIENTATION_EPSILON;
        if n == 2 {
            let qx = c.x - second.x;
            let qz = c.z - second.z;
            let qy = c.y - second.y;
            let len = ((qz * qz) + ((qx * qx) + (qy * qy))).sqrt();
            let k = 1.0f32 / len;
            let (nx, nz, ny) = (qx * k, qz * k, qy * k);
            if len > eps && (nz * uz) + ((nx * ux) + (ny * uy)) >= min_cos {
                *out = second;
                return true;
            }
        }
        let qx = c.x - out.x;
        let qz = c.z - out.z;
        let qy = c.y - out.y;
        let len = (((qx * qx) + (qy * qy)) + (qz * qz)).sqrt();
        let k = 1.0f32 / len;
        let (nx, nz, ny) = (qx * k, qz * k, qy * k);
        len > eps && (uz * nz) + ((ux * nx) + (uy * ny)) >= min_cos
    }

    /// Walks the current path backwards from its last segment, then the history paths from newest to oldest, testing each segment with `find_path_intersection` at a 0.1 cosine threshold. Returns true at the first hit.
    /// With no hit, `out` is `pos - heading * dist`, where the heading is that of the current segment or the stored orientation. The segment counter is unsigned, so `size - 2` wraps.
    pub fn find_back_position(
        this: &dyn VehicleClass,
        pos: &Vector3,
        out: &mut Vector3,
        dist: f32,
        history: &VecDeque<PathNode>,
    ) -> bool {
        if let Some(c) = ctx().try_city() {
            let _ = c.get_traffic_network();
        }
        let t = this.traffic();
        let path = t.path.borrow().as_ref().map(|p| p.points.clone());
        let orient = this.automaton().orientation.get();
        Self::find_back_from(path.as_deref(), t.path_index.get(), orient, pos, out, dist, history.len(), |i| {
            let node = &history[i];
            let occ = node.occupant.as_ref()?;
            let pi = occ.get_path_info()?;
            pi.get_path_by_key(node.key, None).map(|p| p.points)
        })
    }

    /// The walk and fallback of `find_back_position`, split out so they can be driven directly. `path` is the current path, `idx` the current index, `orient` the stored orientation, and `history_path(i)` the points of history node `i`. A None result from any lookup ends the walk.
    /// History is visited from newest (`len - 1`) down to 1, so node 0 is never walked.
    pub fn find_back_from(
        path: Option<&[Vector3]>,
        idx: i32,
        orient: Vector3,
        pos: &Vector3,
        out: &mut Vector3,
        dist: f32,
        history_len: usize,
        mut history_path: impl FnMut(usize) -> Option<Vec<Vector3>>,
    ) -> bool {
        if let Some(first) = path {
            let mut pts = first.to_vec();
            let mut seg_end = *pts.last().expect("cSC4Vehicle::FindBackPosition: empty path (UB in the original)");
            let mut i = (pts.len().trunc::<u32>()).wrapping_sub(2);
            let mut cursor = 0usize;
            let mut found = false;
            loop {
                if (pts.len() as u64) > u64::from(i) {
                    let seg_start = pts[i as usize];
                    found = Self::find_path_intersection(&seg_start, &seg_end, pos, dist, out, 0.1);
                    if found {
                        break;
                    }
                    seg_end = seg_start;
                }
                if i == 0 {
                    if cursor != 0 {
                        cursor -= 1;
                        if cursor == 0 {
                            break;
                        }
                    } else {
                        if history_len == 0 {
                            break;
                        }
                        cursor = history_len;
                    }
                    let Some(p) = history_path(cursor - 1) else { break };
                    pts = p;
                    i = (pts.len().trunc::<u32>()).wrapping_sub(2);
                } else {
                    i = i.wrapping_sub(1);
                }
            }
            if found {
                return true;
            }
        }
        let mut h = orient;
        if let Some(p) = path
            && idx >= 0
            && ((p.len().wrap::<i64>() - 1).cast_unsigned()) > idx.wrap::<u64>()
        {
            let (p1, p0) = (p[idx.wrap::<usize>() + 1], p[idx.wrap::<usize>()]);
            let dx = p1.x - p0.x;
            let dz = p1.z - p0.z;
            let dy = p1.y - p0.y;
            let len = ((dz * dz) + ((dx * dx) + (dy * dy))).sqrt();
            if len >= KF_AUTOMATON_ORIENTATION_EPSILON {
                let k = 1.0f32 / len;
                h = Vector3 { x: dx * k, y: dy * k, z: dz * k };
            }
        }
        *out = Vector3 { x: pos.x - h.x * dist, y: pos.y - h.y * dist, z: pos.z - h.z * dist };
        false
    }

    /// If the automata flag 0x2000 is set, `max` is 0, or there is no network occupant, returns true without saving.
    /// Otherwise the node (occupant and key) replaces any back node with the same occupant, is pushed, and the front is dropped while the size exceeds `max`. Returns false.
    pub fn save_path_history(this: &dyn VehicleClass, history: &mut VecDeque<PathNode>, max: u8) -> bool {
        let r = this.check_automata_flag(0x2000);
        if r || max == 0 {
            return r;
        }
        let t = this.traffic();
        let occ = t.network_occupant.borrow().clone();
        if occ.is_none() {
            return r;
        }
        let node = PathNode { occupant: occ.clone(), key: t.rd(|s| s.path_key) };
        if let Some(back) = history.back()
            && same_occupant(back.occupant.as_ref(), occ.as_ref())
        {
            let old = history.pop_back();
            drop(old);
        }
        history.push_back(node);
        while history.len() > max as usize {
            let old = history.pop_front();
            drop(old);
        }
        false
    }

    /// Starts the base trip. With a path and without flag 0x2000, a positive trailing distance becomes `min(d, safe distance)`. The vehicle is placed that far along from the first path point, heading from the reached segment (the last one if that fails), and moved to the back point. Flag 32 is cleared.
    /// Otherwise the vehicle snaps to the path position.
    pub fn start_trip(
        this: &dyn VehicleClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        b: bool,
    ) -> bool {
        let r = traffic_start_trip(this, occ, key, b);
        let t = this.traffic();
        if !r || t.path.borrow().is_none() {
            return r;
        }
        if this.automaton().check_automata_flag(0x2000) {
            return r;
        }
        let v = this.vehicle();
        let d = v.trailer_distance();
        if d > 0.0 {
            let s = this.get_safe_distance();
            let m = if d < s { d } else { s };
            v.put_trailer_distance(m);
            let pts = t.path.borrow().as_ref().map(|p| p.points.clone()).unwrap();
            let start = pts[0];
            let mut out = v.path_pos();
            let mut remaining = v.trailer_distance();
            let ok = t.interpolate_along_path(
                this.as_traffic_class(),
                m,
                &start,
                &mut out,
                Some(&t.path_index),
                Some(&pts),
                Some(&mut remaining),
            );
            v.put_path_pos(out);
            v.put_trailer_distance(remaining);
            let (p1, p0) = if ok {
                let i = (t.path_index.get() as isize).cast_unsigned();
                (pts[i + 1], pts[i])
            } else {
                let k = (pts.len().trunc::<u32>()).wrapping_sub(2) as usize;
                (pts[k + 1], pts[k])
            };
            let dd = Vector3 { x: p1.x - p0.x, y: p1.y - p0.y, z: p1.z - p0.z };
            let dir = blended_heading(dd, v.prev_orient()).unwrap_or_else(|| v.prev_orient());
            let len = this.automaton().rd(|s| s.radius);
            let pp = v.path_pos();
            let back =
                Vector3 { x: pp.x - (dir.x * len) * 0.5, y: pp.y - (dir.y * len) * 0.5, z: pp.z - (dir.z * len) * 0.5 };
            this.automaton().destination.set(back);
            this.move_to(Some(&v3(&back)), Some(&v3(&dir)));
            v.put_prev_orient(dir);
            this.automaton().set_automata_flag(32, false);
            return r;
        }
        let pi = t.path_info.borrow().clone().expect("cSC4Vehicle::StartTrip: path without path info");
        let pts = t.path.borrow().as_ref().map(|p| p.points.clone());
        let mut pp = v.path_pos();
        pi.snap_point_to_path(&mut pp, pts.as_deref());
        v.put_path_pos(pp);
        r
    }

    /// Swaps in the new network occupant and takes its path info, or the path for the key when no path is given.
    /// With both a path and info: stores the key, info, path, and resets the index to 0. Unless `keep` is set, the vehicle is placed on the first offset point heading toward the second. With `keep`, automata flag 4 is cleared.
    /// Otherwise the path, info and index are cleared.
    /// On a new occupant, the tunnel fade is applied and the traffic network exits and enters, then the leader is found when collisions are on.
    pub fn set_path(
        this: &dyn VehicleClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        keep: bool,
    ) -> bool {
        let t = this.traffic();
        let old = t.network_occupant.borrow().clone();
        let old_key = this.get_path_key();
        let new = occ.cloned();
        if !same_occupant(old.as_ref(), new.as_ref()) {
            let prev = std::mem::replace(&mut *t.network_occupant.borrow_mut(), new.clone());
            drop(prev);
        }
        let mut pi: Option<Rc<dyn PathInfoInterface>> = None;
        let mut path = path.cloned();
        if new.is_some() {
            let cur = t.network_occupant.borrow().clone().unwrap();
            pi = cur.get_path_info();
            if let Some(p) = &pi
                && path.is_none()
            {
                path = p.get_path_by_key(key, None);
            }
        }
        if let (Some(p), Some(info)) = (path, pi.clone()) {
            t.put_path_key(key);
            *t.path_info.borrow_mut() = Some(info);
            *t.path.borrow_mut() = Some(p.clone());
            t.path_index.set(0);
            if keep {
                this.set_automata_flag(4, false);
            } else {
                let mut a = p.points[0];
                this.offset_path_point(&mut a);
                let pts = t.path.borrow().as_ref().map(|p| p.points.clone()).unwrap();
                let mut b = pts[1];
                this.offset_path_point(&mut b);
                let v = this.vehicle();
                v.put_path_pos(a);
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let dz = b.z - a.z;
                let len = (((dx * dx) + (dy * dy)) + (dz * dz)).sqrt();
                let k = 1.0f32 / len;
                let dir = Vector3 { x: dx * k, y: dy * k, z: k * dz };
                let l = this.automaton().rd(|s| s.radius);
                let back =
                    Vector3 { x: a.x - (dir.x * l) * 0.5, y: a.y - (dir.y * l) * 0.5, z: a.z - (dir.z * l) * 0.5 };
                this.move_to(Some(&v3(&back)), Some(&v3(&dir)));
            }
        } else {
            *t.path.borrow_mut() = None;
            let p = t.path_info.borrow_mut().take();
            drop(p);
            t.path_index.set(0);
        }
        let cur = t.network_occupant.borrow().clone();
        if !same_occupant(cur.as_ref(), old.as_ref()) {
            let tunnel = |o: &Option<Rc<dyn NetworkOccupantInterface>>| -> bool {
                match o {
                    Some(o) if o.has_network_flag(0x80000) => {
                        // Whether the occupant implements the tunnel network occupant interface.
                        o.as_tunnel_occupant().is_some()
                    }
                    _ => false,
                }
            };
            let into = tunnel(&cur);
            let from = tunnel(&old);
            if into && !from {
                this.set_opacity(0.0, 0.8);
                if this.find_state(16).is_some() {
                    ::av_lib::sl_accessor::aems().expect("SL::AEMS").start_sound(AEMSEvents_AEMSEventType(14));
                }
            }
            if from {
                this.set_opacity(1.0, 0.1);
                if this.find_state(16).is_some() {
                    ::av_lib::sl_accessor::aems().expect("SL::AEMS").end_sound(AEMSEvents_AEMSEventType(14));
                }
            }
        }
        if let Some(map) = ctx().try_city().and_then(|c| c.get_traffic_network()) {
            let me = this
                .me_automaton()
                .and_then(|a| crate::traffic_automata::traffic_ops(&a))
                .expect("cSC4Vehicle is a cSC4TrafficAutomaton");
            if old.is_some() {
                map.exit_network(&me, old.as_ref(), old_key);
            }
            if cur.is_some() {
                map.enter_network(&me, cur.as_ref());
                if this.get_detect_collisions() {
                    let l = this.find_leader();
                    let prev = std::mem::replace(&mut *this.automaton().leader.borrow_mut(), l);
                    drop(prev);
                }
            }
        }
        true
    }

    /// Returns 16 without a path or without flag 16. Otherwise returns the distance to the last path point, or 0 under the max stoplight distance.
    /// With a leader and collisions on, the leader's position, heading and radius give its back point. The result is `min(d, ...)` of that back point, measured against the leader's center or back point. Without a leader, the result is `min(d, 16)`.
    pub fn get_safe_distance(this: &dyn VehicleClass) -> f32 {
        let v = this.vehicle();
        let pos = v.path_pos();
        let has_path = this.traffic().path.borrow().is_some();
        let last = if has_path && this.check_automata_flag(16) {
            Some(
                *this
                    .traffic()
                    .path
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .points
                    .last()
                    .expect("cSC4Vehicle::GetSafeDistance: empty path"),
            )
        } else {
            None
        };
        let leader = this.automaton().leader.borrow().clone();
        let lead = match leader {
            Some(l) if this.get_detect_collisions() => {
                let mut lp = [0.0f32; 3];
                let mut lo = [0.0f32; 3];
                l.get_position(&mut lp);
                l.get_orientation(&mut lo);
                Some((lp, lo, l.get_radius()))
            }
            _ => None,
        };
        Self::safe_distance_from(&pos, last.as_ref(), lead, this.automaton().rd(|s| s.radius))
    }

    /// Arithmetic of `get_safe_distance`, split out so it can be driven directly. `pos` is the trailing position, `last` the last path point when there is a path and flag 16, `leader` the leader's position, orientation and radius when collisions are on, and `length` the vehicle length.
    pub fn safe_distance_from(
        pos: &Vector3,
        last: Option<&Vector3>,
        leader: Option<([f32; 3], [f32; 3], f32)>,
        length: f32,
    ) -> f32 {
        let mut d = SAFE_DEFAULT;
        if let Some(last) = last {
            let dx = last.x - pos.x;
            let dy = last.y - pos.y;
            let dz = last.z - pos.z;
            let s = (dz * dz) + ((dx * dx) + (dy * dy));
            let len = s.sqrt();
            d = if KF_MAX_STOPLIGHT_DISTANCE > len { 0.0 } else { len };
        }
        let minss = |a: f32, b: f32| if a < b { a } else { b };
        let Some((lp, lo, r)) = leader else { return minss(d, SAFE_DEFAULT) };
        let bx = lp[0] - lo[0] * r;
        let by = lp[1] - lo[1] * r;
        let bz = lp[2] - lo[2] * r;
        let (ex, ey, ez) = (bx - pos.x, by - pos.y, bz - pos.z);
        let back = ((ez * ez) + ((ey * ey) + (ex * ex))).sqrt();
        let (cx, cy, cz) = (lp[0] - pos.x, lp[1] - pos.y, lp[2] - pos.z);
        let center = ((cz * cz) + ((cx * cx) + (cy * cy))).sqrt();
        let sel = if back <= center { SAFE_BACK_PAD + back } else { center + SAFE_CENTER_PAD };
        let lim = (length * SAFE_LENGTH_SCALE) + sel;
        minss(d, lim)
    }

    /// Returns the base debug text plus the first model key formatted as hex. Zeros are used when there is no model key. The result lives in a static buffer.
    pub fn get_debug_extra_text(this: &dyn VehicleClass) -> EngineString {
        let k = this.automaton().model_keys.borrow().first().copied();
        let (a, b, c) = match k {
            Some(k) => (k.type_id, k.group_id, k.instance_id),
            None => (0, 0, 0),
        };
        let base = TrafficAutomaton::get_debug_extra_text(this.as_traffic_class());
        use std::fmt::Write as _;
        let mut s = base.as_str().to_string();
        let _ = write!(s, " model:0x{a:16x} 0x{b:16x} 0x{c:16x}");
        EngineString::from(s.as_str())
    }

    /// Writes version 2, then the base data, then the history: a count, and for each node its key and occupied cell x and z. Then writes a 0, the path position, a default vector, and the trailing distance.
    pub fn write(this: &dyn VehicleClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        let r = automaton_write(this, os);
        if !r {
            return r;
        }
        let v = this.vehicle();
        let h = v.path_history.borrow();
        os.set_uint32(h.len().trunc::<u32>());
        for n in h.iter() {
            os.set_uint32(n.key);
            let (mut x, mut z) = (0u32, 0u32);
            n.occupant
                .as_ref()
                .expect("cSC4Vehicle::Write: history node without occupant")
                .get_occupied_cell(&mut x, &mut z);
            os.set_sint32(x.cast_signed());
            os.set_sint32(z.cast_signed());
        }
        os.set_uint32(0);
        ::av_lib::load_save_help::write_s3d_vector3(os, &v.path_pos());
        ::av_lib::load_save_help::write_s3d_vector3(os, &uninit_vector());
        os.set_float32(v.trailer_distance());
        r
    }

    /// Returns false unless the version is 2 and the base read succeeds. Reads and discards the history records (key, x, z), then reads a uint32, the path position, a discarded vector and the trailing distance. Returns true.
    pub fn read(this: &dyn VehicleClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if !automaton_read(this, is) {
            return false;
        }
        let mut n = 0u32;
        is.get_uint32(&mut n);
        let mut i = 0u32;
        if n != 0 {
            loop {
                let (mut k, mut x, mut z) = (0u32, 0i32, 0i32);
                is.get_uint32(&mut k);
                is.get_sint32(&mut x);
                is.get_sint32(&mut z);
                i += 1;
                if i >= n {
                    break;
                }
            }
        }
        let mut zero = 0u32;
        is.get_uint32(&mut zero);
        let v = this.vehicle();
        let mut p = v.path_pos();
        ::av_lib::load_save_help::read_s3d_vector3(is, &mut p);
        v.put_path_pos(p);
        let mut dummy = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        ::av_lib::load_save_help::read_s3d_vector3(is, &mut dummy);
        let mut f = v.trailer_distance();
        is.get_float32(&mut f);
        v.put_trailer_distance(f);
        true
    }

    /// Does nothing unless the headlight state changes.
    /// With `fade`, only the timer is set: a random value between 0.2 and 15, negated when turning off.
    /// Turning off removes both models and releases them. Turning on releases each model and reloads it as an auxiliary model with specifier 1.
    pub fn show_headlights(this: &dyn VehicleClass, on: bool, fade: bool) {
        let v = this.vehicle();
        let has = v.headlight_model_a.borrow().is_some();
        if !(has ^ on) {
            return;
        }
        if fade {
            let r = with_s_random(|r| r.random_double_range_uniform(f64::from(0.2f32), 15.0));
            let t = r.to_f32_lossy();
            v.put_headlight_fade_timer(if on { t } else { -t });
            return;
        }
        if !on {
            let a = v.headlight_model_a.borrow().clone();
            if let Some(m) = &a {
                this.automaton().remove_model_instance(this.as_class(), m);
            }
            let b = v.headlight_model_b.borrow().clone();
            if let Some(m) = &b {
                this.automaton().remove_model_instance(this.as_class(), m);
            }
            let x = v.headlight_model_a.borrow_mut().take();
            drop(x);
            let y = v.headlight_model_b.borrow_mut().take();
            drop(y);
            return;
        }
        let x = v.headlight_model_a.borrow_mut().take();
        drop(x);
        this.load_auxiliary_model(1, &v.headlight_model_a);
        let y = v.headlight_model_b.borrow_mut().take();
        drop(y);
        this.load_auxiliary_model(1, &v.headlight_model_b);
    }

    /// Sets or clears motion-blur automata flag 0x80000 on a change, and clears motion blur when turning off. Returns true.
    pub fn show_motion_blur(this: &dyn VehicleClass, on: bool) -> bool {
        let cur = this.automaton().check_automata_flag(0x80000);
        if !(on ^ cur) {
            return true;
        }
        this.automaton().set_automata_flag(0x80000, on);
        if on {
            return true;
        }
        this.vehicle().clear_motion_blur();
        true
    }
}

// ---- R-O2-02b ---------------------------------------------------------------------------------

/// Player drive command value meaning inactive: -1.0.
const KDRIVE_COMMAND_INACTIVE: f32 = -1.0;

/// Resolves an animated 3D model from its resource key through the resource manager. The lookup seam used by automata.rs.
fn animated_model_from_key(key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
    crate::automata::animated_model_from_key(key)
}
thread_local! {
    /// The vehicle managers this crate created, kept typed next to the interface the city publishes.
    static VEHICLE_MANAGERS: av_iface::concrete_slot::ConcreteSlot<VehicleManager> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

/// The vehicle manager behind the city's automata-manager interface, read from this crate's typed
/// slot: vehicles use the manager's automata and traffic parts directly, which the interface does
/// not carry. The city's vehicle manager is always one this crate created; anything else is a
/// broken invariant.
fn vehicle_manager_of(m: &Rc<dyn AutomataManagerInterface>) -> Rc<VehicleManager> {
    vehicle_manager_behind(m).expect("the city's vehicle manager is not one this crate created")
}
/// The vehicle manager behind an automata-manager interface, or None when the manager is not a
/// vehicle manager this crate created.
pub fn vehicle_manager_behind(m: &Rc<dyn AutomataManagerInterface>) -> Option<Rc<VehicleManager>> {
    VEHICLE_MANAGERS.with(|s| s.get(m))
}
/// Treats the city's vehicle manager as a traffic automata manager, using the same pointer.
fn as_traffic_manager(m: &Rc<dyn AutomataManagerInterface>) -> Rc<dyn TrafficAutomataManagerOps> {
    vehicle_manager_of(m)
}
/// Non-virtual lookup of a colliding automaton on the vehicle manager, passing the manager as receiver.
fn manager_colliding_automaton(
    m: &Rc<dyn AutomataManagerInterface>,
    this: &dyn VehicleClass,
    r: f32,
) -> Option<Rc<dyn AutomatonInterface>> {
    let me = this.me_automaton().expect("cSC4Vehicle: this as cISC4Automaton");
    vehicle_manager_of(m).automata.get_colliding_automaton(&me, r)
}
/// Recalculates leaders on the vehicle manager. The traffic automata manager's implementation is used, not an override.
fn manager_recalculate_leaders(m: &Rc<dyn AutomataManagerInterface>, this: &dyn VehicleClass) {
    let me = this.me_automaton().expect("cSC4Vehicle: this as cISC4Automaton");
    vehicle_manager_of(m).traffic.recalculate_leaders(&me);
}
/// Creates an accident through the traffic automata manager, passing this vehicle's occupant. No null check is made on the manager.
fn create_accident(
    this: &dyn VehicleClass,
    radius: i32,
    time: u32,
) -> Rc<RefCell<crate::traffic_automata::TrafficEffect>> {
    let mgr =
        this.get_traffic_automata_manager().expect("GetTrafficAutomataManager: the original does not test for null");
    let occ = this.as_occupant().expect("cSC4Vehicle: the +0x8 cISC4Occupant");
    mgr.create_accident(&occ, radius, time)
}
/// Tests group membership on the occupant base that `as_occupant` exposes.
fn occupant_is_group(this: &dyn VehicleClass, group: u32) -> bool {
    this.as_occupant().expect("cSC4Vehicle +0x8 cISC4Occupant").is_occupant_group(group)
}
/// The network occupant stored at the start of a traffic network tile info record, read through the `TileInfo` view in `traffic_automata.rs`.
fn tile_info_occupant(t: &Rc<TrafficNetworkMap_TileInfo>) -> Option<Rc<dyn NetworkOccupantInterface>> {
    crate::traffic_automata::traffic_tile_info(t).network_occupant()
}
/// The next node of the cell's list (`TileInfo`), through the same cast.
fn tile_info_next(t: &Rc<TrafficNetworkMap_TileInfo>) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
    crate::traffic_automata::traffic_tile_info(t).next()
}
/// The splash visual effect of the plummet automata state.
fn plummet_effect(s: &crate::automata::AutomataStatePlummet) -> Option<Rc<dyn VisualEffectInterface>> {
    s.splash_effect.clone()
}
fn set_plummet_effect(s: &mut crate::automata::AutomataStatePlummet, e: Option<Rc<dyn VisualEffectInterface>>) {
    s.splash_effect = e;
}
/// The pull-over automata state's heading, then its side vector.
fn pull_over_vectors(s: &crate::automata::AutomataStatePullOver) -> [f32; 6] {
    [s.heading[0], s.heading[1], s.heading[2], s.side_vector[0], s.side_vector[1], s.side_vector[2]]
}
fn set_pull_over_vectors(s: &mut crate::automata::AutomataStatePullOver, v: [f32; 6]) {
    s.heading = [v[0], v[1], v[2]];
    s.side_vector = [v[3], v[4], v[5]];
}

fn with_plummet<R>(st: &RefCell<tAutomataState>, f: impl FnOnce(&mut crate::automata::AutomataStatePlummet) -> R) -> R {
    let mut b = st.borrow_mut();
    f(b.as_state_mut().expect("tAutomataStatePlummet"))
}
fn with_pull_over<R>(
    st: &RefCell<tAutomataState>,
    f: impl FnOnce(&mut crate::automata::AutomataStatePullOver) -> R,
) -> R {
    let mut b = st.borrow_mut();
    f(b.as_state_mut().expect("tAutomataStatePullOver"))
}

/// The Transform the effects get: flags `f0`/`f1`, identity rotation, `pos`, scale 1.
pub(crate) fn transform_at(generation: u8, flags: u8, pos: [f32; 3]) -> Transform {
    let r = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
    Transform {
        generation,
        flags,
        rot: Matrix3 { rows: [r(1.0, 0.0, 0.0), r(0.0, 1.0, 0.0), r(0.0, 0.0, 1.0)] },
        trans_scale: [pos[0], pos[1], pos[2], 1.0],
    }
}

use framework::x86::cvttss2si64_low32 as cvttss2si_low32;

/// `rsqrtss` as the original's `asinf` runs it (copy of the private one in `av-scene3d/src/animated_model.rs`).
fn rsqrtss(d: f32) -> f32 {
    (1.0 / f64::from(d).sqrt()).to_f32_lossy()
}

/// `x86_64` `asinf`: a copy of the implementation in av_scene3d's `animated_model.rs`, kept private there.
fn asinf_x86(v: f32) -> f32 {
    let k = f64::from_bits;
    let (pi2, c548, c550, c560, c568) = (
        k(0x3FF9_21FB_5444_2D18),
        k(0x3FAA_7F28_19B2_8221),
        k(0xBF5B_0F1B_6148_BC69),
        k(0x4013_FFFF_ED40_0007),
        k(0xC00A_AAAA_BC2A_AAAF),
    );
    let (c580, c588, c590, c598) =
        (k(0x3FFD_56F2_A71A_09C0), k(0xBFF7_B912_FDCD_7ADB), k(0x3FF9_1189_44A1_A3B1), k(0x4000_71C2_DE97_B47E));
    let (c5a0, c5a8, c5b0, c5b8) =
        (k(0x402C_1337_9E04_F3DD), k(0x4039_65DC_0FC9_2BE7), k(0x4005_BD56_966F_3453), k(0xC020_9FDD_79B2_743A));
    let half_pi_f = k(0x3FF9_21FB_323A_E5AF);
    let x = f64::from(v);
    let tail = |d: f64, lo: f64, hi: f64, c: f64| {
        let r = f64::from(rsqrtss(d.to_f32_lossy()));
        let d2 = d * r;
        let r2 = r * d2;
        (lo * d2) * (hi * c) * ((c568 + r2) * r2 + c560)
    };
    if x > 0.57 {
        if x >= 1.0 {
            return if x == 1.0 { half_pi_f.to_f32_lossy() } else { f32::NAN };
        }
        return (tail(1.0 - x, (c5b0 + x) * x + c5a0, (c5b8 + x) * x + c5a8, c550) + pi2).to_f32_lossy();
    }
    if !(x >= -0.57) {
        if x > -1.0 {
            return (tail(1.0 + x, (c5b0 - x) * x - c5a0, (c5b8 - x) * x - c5a8, -c550) - pi2).to_f32_lossy();
        }
        if x.is_nan() {
            return x.to_f32_lossy();
        }
        return if x == -1.0 { (-half_pi_f).to_f32_lossy() } else { f32::NAN };
    }
    let x2 = x * x;
    ((((c580 + x2) * x2 + c590) * (c548 * x)) * (((c588 + x2) * x2 + c598) * x2) + x).to_f32_lossy()
}

/// The tAutomataStatePlayerDrive members the player-drive functions use (offsets of the
/// original), implemented by automata.rs's `AutomataStatePlayerDrive` (and by the test's fake).
pub trait PlayerDriveMembers {
    /// The acceleration.
    fn f38(&self) -> f32;
    fn set_f38(&mut self, v: f32);
    /// The speed.
    fn f3c(&self) -> f32;
    fn set_f3c(&mut self, v: f32);
    /// The damage.
    fn f70(&self) -> u32;
    fn set_f70(&mut self, v: u32);
    /// The accident.
    fn set_f80(&mut self, v: Rc<RefCell<crate::traffic_automata::TrafficEffect>>);
    /// The damage effect.
    fn f98(&self) -> Option<Rc<dyn VisualEffectInterface>>;
    fn set_f98(&mut self, v: Option<Rc<dyn VisualEffectInterface>>);
    /// The network the car is on (reference counted).
    fn fa0(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
    fn set_fa0(&mut self, v: Option<Rc<dyn NetworkOccupantInterface>>);
    /// The first two drive commands.
    fn fa8(&self) -> f32;
    fn fac(&self) -> f32;
    fn f254(&self) -> bool;
}

impl PlayerDriveMembers for crate::automata::AutomataStatePlayerDrive {
    fn f38(&self) -> f32 {
        self.speed_38
    }
    fn set_f38(&mut self, v: f32) {
        self.speed_38 = v;
    }
    fn f3c(&self) -> f32 {
        self.speed
    }
    fn set_f3c(&mut self, v: f32) {
        self.speed = v;
    }
    fn f70(&self) -> u32 {
        self.damage
    }
    fn set_f70(&mut self, v: u32) {
        self.damage = v;
    }
    fn set_f80(&mut self, v: Rc<RefCell<crate::traffic_automata::TrafficEffect>>) {
        self.accident = Some(v);
    }
    fn f98(&self) -> Option<Rc<dyn VisualEffectInterface>> {
        self.damage_effect.clone()
    }
    fn set_f98(&mut self, v: Option<Rc<dyn VisualEffectInterface>>) {
        self.damage_effect = v;
    }
    fn fa0(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.network.clone()
    }
    fn set_fa0(&mut self, v: Option<Rc<dyn NetworkOccupantInterface>>) {
        self.network = v;
    }
    fn fa8(&self) -> f32 {
        self.command_press_times[0]
    }
    fn fac(&self) -> f32 {
        self.command_press_times[1]
    }
    fn f254(&self) -> bool {
        self.speed_flag != 0
    }
}

impl Vehicle {
    /// Random path offset: a uniform value in the tuning range, cast to f32.
    pub fn path_offset_random() -> f32 {
        let (lo, hi) = with_tuning_params(|t| (t.floats_1a4[2], t.floats_1a4[3]));
        with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi))).to_f32_lossy()
    }

    /// Finds a colliding automaton within radius `r` through the city's vehicle manager.
    pub fn get_colliding_automaton(this: &dyn VehicleClass, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
        let m = ctx().city().get_vehicle_manager().expect("GetVehicleManager");
        manager_colliding_automaton(&m, this, r)
    }

    /// Asks the vehicle manager to recalculate leaders for this vehicle.
    pub fn recalculate_leaders(this: &dyn VehicleClass) {
        let m = ctx().city().get_vehicle_manager().expect("GetVehicleManager");
        manager_recalculate_leaders(&m, this);
    }

    /// Returns the city's vehicle manager.
    pub fn get_traffic_automata_manager() -> Option<Rc<dyn TrafficAutomataManagerOps>> {
        ctx().city().get_vehicle_manager().map(|m| as_traffic_manager(&m))
    }

    /// Speed modifier: starts from the base automaton's modifier. With a network occupant and a behavior other than 16 and without flag 0x1000, an elevated network (type 12, or type 2 more than 5 above terrain inside the city) multiplies by the elevated tuning factor. Otherwise the modifier is multiplied by the factor for the first matching network type from 0 to 13.
    /// Then, unless behavior is 16 or the network is elevated, the turn factor applies (scaled by 0.6 for a U-turn key). Without flag 0x40, a slope factor applies from the arcsine of the direction's y component. Uphill reduces the speed by the ratio; downhill is always 1, because a negative ratio is clamped to 1.
    pub fn get_speed_modifier(this: &dyn VehicleClass) -> f32 {
        let m = crate::automata::Automaton::get_speed_modifier(this.as_class());
        let net = this.traffic().network_occupant.borrow().clone();
        let Some(net) = net else { return m };
        let behavior = this.get_behavior();
        let a = this.automaton();
        let raised = || {
            let p = a.position.get();
            if !ctx().city().location_is_in_bounds(p.x, p.z) {
                return false;
            }
            let alt = ctx().terrain().get_altitude(p.x, p.z);
            p.y - alt > 5.0
        };
        let npoints = || this.traffic().path.borrow().as_ref().map(|p| p.points.len());
        Self::speed_modifier_from(
            m,
            behavior,
            &|t| net.is_of_type(NetworkManager_eNetworkType(t)),
            &raised,
            &|f| this.check_automata_flag(f),
            this.traffic().rd(|s| s.path_key),
            &npoints,
            a.orientation.get().y,
        )
    }

    /// Checks in order: network type 12; type 2 raised in the city more than 5 above terrain; automata flag 0x1000; types 0 through 13; the path key and path point count; automata flag 0x40; and the direction's y component.
    #[allow(clippy::too_many_arguments)]
    pub fn speed_modifier_from(
        mut m: f32,
        behavior: u32,
        is_of_type: &dyn Fn(u32) -> bool,
        raised: &dyn Fn() -> bool,
        has_flag: &dyn Fn(u32) -> bool,
        key: u32,
        npoints: &dyn Fn() -> Option<usize>,
        y: f32,
    ) -> f32 {
        let elevated = if is_of_type(12) { true } else { is_of_type(2) && raised() };
        let flag1000 = has_flag(0x1000);
        if behavior != 16 && !flag1000 {
            if elevated {
                return m * with_tuning_params(|t| t.floats_158[2]);
            }
            for i in 0..13u32 {
                if is_of_type(i) {
                    m *= with_tuning_params(|t| t.floats_158[i as usize]);
                    break;
                }
            }
        }
        if behavior == 16 || elevated {
            return m;
        }
        let (k0, k1) = (key.trunc::<u8>(), (key >> 8).trunc::<u8>());
        let turn = with_tuning_params(|t| t.floats_120[6]);
        if k1 == k0 {
            m *= turn * 0.6f32;
        } else if (k0.wrapping_add(1) & 3) != k1 && matches!(npoints(), Some(n) if n >= 4) {
            m *= turn;
        }
        if has_flag(0x40) {
            return m;
        }
        let s = asinf_x86(y);
        let (k4, k8) = with_tuning_params(|t| (t.floats_1a4[4], t.floats_1a4[5]));
        let f = if y > 0.0 {
            let v = (s * k8) / k4;
            let mn = if k8 < v { k8 } else { v };
            if v < 0.0 { 1.0 } else { 1.0 - mn }
        } else if y < 0.0 {
            let v = (s * k8) / k4;
            let mn = if k8 < v { k8 } else { v };
            if v < 0.0 { 1.0 } else { mn + 1.0 }
        } else {
            return m;
        };
        m * f
    }

    /// When flag 1 is clear, flag 2 is set and the vehicle is inside the city, and it is more than 5 away from the greater of water level and terrain height, pushes the plummet state.
    /// Otherwise defers to the base automaton's handling.
    pub fn handle_network_occupant_removed(this: &dyn VehicleClass) {
        if !this.check_automata_flag(1) && this.check_automata_flag(2) {
            let p = this.automaton().position.get();
            if ctx().city().location_is_in_bounds(p.x, p.z) {
                let t = ctx().terrain();
                let alt = t.get_altitude(p.x, p.z);
                let water = t.get_water_level_xz(p.x, p.z);
                let top = if water > alt { water } else { alt };
                let d = (p.y - top).abs();
                if d > 5.0 {
                    this.push_state(14, None, -1.0, false, 0, 0, None);
                    return;
                }
            }
        }
        this.traffic().handle_network_occupant_removed(this.as_traffic_class());
    }

    /// Plummet tick. While the tip timer runs, the heading's y component swings around its stored base within ±0.05, reversing direction at each end, and the vehicle is moved to that heading.
    /// Otherwise the vehicle falls: y increases by the fall speed times `dt`, and the fall speed decreases by `dt / 1200`. The fade timer stops the splash and removes the car at zero. Outside the city the car is removed. At ground or water with no timer, the fall speed resets to 1/3600; over water a `car_splash` effect plays, opacity drops to 0, and the fade timer is set to a random value times 1000. Otherwise the car is removed.
    /// Moves to the new y position. Returns true.
    pub fn do_plummet_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return true;
        }
        let st = this.get_state().expect("cSC4Vehicle::DoPlummetTick without a state");
        let a = this.automaton();
        let f44 = with_plummet(&st, |s| s.float_44);
        if f44 > 0.0 {
            let d = a.orientation.get();
            let y = with_plummet(&st, |s| {
                s.float_44 = f44 - dt;
                let k = s.float_3c;
                let mut y = ((dt * 0.01f32) * k) + d.y;
                let lo = -0.05f32 + s.start_height;
                if lo > y {
                    y = lo;
                    s.float_3c = -k;
                } else {
                    let hi = s.start_height + 0.05f32;
                    if y > hi {
                        y = hi;
                        s.float_3c = -k;
                    }
                }
                y
            });
            let inv = 1.0f32 / (((d.x * d.x) + (y * y)) + (d.z * d.z)).sqrt();
            this.move_to(None, Some(&[d.x * inv, y * inv, inv * d.z]));
            return true;
        }
        let p = a.position.get();
        let y = (with_plummet(&st, |s| s.float_38) * dt) + p.y;
        let mut t48 = with_plummet(&st, |s| s.float_48);
        if t48 > 0.0 {
            t48 -= dt;
            with_plummet(&st, |s| s.float_48 = t48);
            if t48 <= 0.0 {
                let e = with_plummet(&st, |s| plummet_effect(s));
                if let Some(e) = e {
                    e.stop(VisualEffectTransitionType(0));
                    with_plummet(&st, |s| set_plummet_effect(s, None));
                }
                this.remove(false);
            }
        }
        if !this.check_automata_flag(1) {
            let k = (dt * -0.00083333347f32) + with_plummet(&st, |s| s.float_38);
            with_plummet(&st, |s| s.float_38 = k);
            if ctx().city().location_is_in_bounds(p.x, p.z) {
                let t = ctx().terrain();
                let alt = t.get_altitude(p.x, p.z);
                let water = t.get_water_level_xz(p.x, p.z);
                let top = if water > alt { water } else { alt };
                if top >= y && with_plummet(&st, |s| s.float_48) <= 0.0 {
                    with_plummet(&st, |s| s.float_38 = 0.0002777778);
                    if y > alt {
                        let mut e = with_plummet(&st, |s| plummet_effect(s));
                        ctx().effects_manager().create_visual_effect_by_name("car_splash", &mut e);
                        with_plummet(&st, |s| set_plummet_effect(s, e.clone()));
                        let e = e.expect("car_splash");
                        e.set_source_transform(&transform_at(1, 1, [p.x + 0.0, y + 0.0, p.z + 0.0]));
                        e.start(VisualEffectTransitionType(0));
                        let r = with_s_random(av_iface::RandomSuper::random_double_uniform).to_f32_lossy();
                        this.set_opacity(0.0, r);
                        with_plummet(&st, |s| s.float_48 = r * 1000.0);
                    } else {
                        with_plummet(&st, |s| s.float_48 = 0.0);
                        this.remove(false);
                    }
                }
            } else {
                this.remove(false);
            }
        }
        this.move_to(Some(&[p.x, y, p.z]), None);
        true
    }

    /// Pull-over tick. When the timer is 0, the speed is set to 1/240, the heading is normalized, the side vector is derived from it, and the vehicle turns toward the controller's occupant.
    /// While the value stays below 1000, the vehicle steps forward by current speed times `dt`, and sideways by `length * 1.5 * dt / 1000` onto the road altitude. The new heading is used when its y is not NaN, the vehicle moves, and a counter is cleared.
    /// Otherwise it moves to the stored heading and pops its state when the cell has 4 or more connections, or when the controller says the point is out of radius.
    /// The timer increases by `dt`. Returns true.
    pub fn do_pull_over_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return true;
        }
        let st = this.get_state().expect("cSC4Vehicle::DoPullOverTick without a state");
        let a = this.automaton();
        let t38 = with_pull_over(&st, |s| s.float_38);
        if t38 == 0.0 {
            this.set_speed(0.0041666673, 1.0);
            let d = a.orientation.get();
            let inv = 1.0f32 / (((d.y * d.y) + (d.x * d.x)) + (d.z * d.z)).sqrt();
            let n = [d.x * inv, d.y * inv, inv * d.z];
            let perp_a = (n[0] * 0.0f32) + n[1];
            let partial = n[1] * 0.0f32;
            let sum_x = partial + n[0];
            let eps_x = n[0] * 4.371139e-8f32;
            let side_x = (partial - eps_x) - n[2];
            let eps_z = 0.0f32 * n[2];
            let side_y = perp_a - eps_z;
            let eps_y = n[2] * 4.371139e-8f32;
            let side_z = sum_x - eps_y;
            let mut side = [side_x, side_y, side_z];
            let ctl = with_pull_over(&st, |s| s.base.controller.clone()).expect("tAutomataStatePullOver +0x10");
            if let Some(o) = ctl.get_occupant() {
                let mut q = [0.0f32; 3];
                o.get_position(&mut q);
                let p = a.position.get();
                let (dx, dy, dz) = (p.x - q[0], p.y - q[1], p.z - q[2]);
                if ((dz * side[2]) + ((dx * side[0]) + (dy * side[1]))) < 0.0 {
                    side = [-side[0], -side[1], -side[2]];
                }
            }
            with_pull_over(&st, |s| set_pull_over_vectors(s, [n[0], n[1], n[2], side[0], side[1], side[2]]));
        } else if t38 < 1000.0 {
            let step = this.get_current_speed() * dt;
            if step > 0.0 {
                let [fx, fy, fz, mut sx, mut sy, mut sz] = with_pull_over(&st, |s| pull_over_vectors(s));
                let sq = (sz * sz) + ((sy * sy) + (sx * sx));
                if sq > 0.0 {
                    let k = (((a.rd(|s| s.radius) * 1.5f32) * dt) / 1000.0f32) / sq.sqrt();
                    sx *= k;
                    sy *= k;
                    sz *= k;
                }
                let (mut gx, mut gy, mut gz) = (fx, fy, fz);
                let len = (gz * gz) + ((gy * gy) + (gx * gx));
                if len > 0.0 {
                    let k = step / len.sqrt();
                    gx *= k;
                    gy *= k;
                    gz *= k;
                }
                let p = a.position.get();
                let (px, py, pz) = (gx + p.x, gy + p.y, gz + p.z);
                let (qx, qz) = (sx + px, sz + pz);
                let _ = sy + py;
                let alt = ctx().traffic_network_map().get_road_altitude(qx, qz);
                let (dx, dy, dz) = (qx - p.x, alt - p.y, qz - p.z);
                let inv = 1.0f32 / ((dz * dz) + ((dx * dx) + (dy * dy))).sqrt();
                let n = [dx * inv, dy * inv, dz * inv];
                let b = n[1].to_bits();
                if (b & 0x7f80_0000) != 0x7f80_0000 || b.trailing_zeros() >= 23 {
                    a.orientation.set(Vector3 { x: n[0], y: n[1], z: n[2] });
                }
                a.position.set(Vector3 { x: qx, y: alt, z: qz });
                this.move_to(Some(&[qx, alt, qz]), Some(&n));
            }
            a.put_actual_speed(0.0);
        } else {
            let v = with_pull_over(&st, |s| pull_over_vectors(s));
            a.orientation.set(Vector3 { x: v[0], y: v[1], z: v[2] });
            this.move_to(None, Some(&[v[0], v[1], v[2]]));
            let p = a.position.get();
            let (mut cx, mut cz) = (0i32, 0i32);
            ctx().city().position_to_cell(p.x, p.z, &mut cx, &mut cz);
            let n = ctx().traffic_sim().get_connection_count(TrafficSimulator_NetworkType(1), cx, cz);
            if n >= 4 {
                this.pop_state();
            }
            let ctl = with_pull_over(&st, |s| s.base.controller.clone()).expect("tAutomataStatePullOver +0x10");
            if !ctl.is_point_within_radius(&[p.x, p.y, p.z], None) {
                this.pop_state();
            }
        }
        with_pull_over(&st, |s| s.float_38 += dt);
        true
    }

    /// Computes the new speed, stored in the direction's y-related speed field, and returns the desired speed for the tween. The group check uses the occupant group 0x4202, tested after the new speed is stored.
    pub fn player_drive_desired_speed(
        s: &mut dyn PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
        accel: bool,
        reverse: bool,
        dt: f32,
        dir_y: f32,
        group: &dyn Fn() -> bool,
    ) -> f32 {
        let cur_speed = s.f3c();
        let mut max_speed = p.f[0];
        let mut target;
        if reverse {
            target = p.f[1];
        } else {
            max_speed *= p.f[4];
            target = p.f[4] * p.f[1];
        }
        if !(cur_speed < 0.0) || !s.f254() {
            if !accel {
                target = 0.0;
            }
            target = if 0.0f32 == cur_speed { target } else { 0.0 };
        }
        let next_speed = cur_speed + (s.f38() * dt);
        let clamped = if max_speed < next_speed { max_speed } else { next_speed };
        let mut new_speed = if next_speed < target { target } else { clamped };
        if s.fa8() == KDRIVE_COMMAND_INACTIVE && s.fac() == KDRIVE_COMMAND_INACTIVE {
            let decel = (dt / 1000.0f32) * p.f[5];
            if new_speed > 0.0 {
                new_speed -= decel;
                if new_speed < 0.0 {
                    new_speed = 0.0;
                }
            } else {
                new_speed += decel;
                if new_speed > 0.0 {
                    new_speed = 0.0;
                }
            }
        }
        s.set_f3c(new_speed);
        let dir_val = dir_y;
        let dir_abs = dir_val.abs();
        let mut desired = new_speed;
        if dir_abs > 0.2f32 {
            let opposite = (new_speed < 0.0) ^ (dir_val < 0.0);
            if !reverse {
                if !opposite {
                    if dir_abs > 0.8f32 {
                        new_speed = 0.0;
                    } else {
                        new_speed *= (2.0f32 - dir_abs) * 0.5f32;
                    }
                }
            } else if !opposite {
                new_speed *= (4.0f32 - dir_abs) * 0.25f32;
            }
            desired = (((dir_val * dir_abs) * -0.0003f32) * dt) + new_speed;
        }
        if group() && ((desired < 0.0) ^ (s.f3c() < 0.0)) {
            desired = 0.0;
        }
        let result = if s.f254() { desired } else { 0.0 };
        if desired < 0.0 { result } else { desired }
    }

    /// Passes the result of `player_drive_desired_speed` to the tween as the desired speed, with 0 as the second argument.
    pub fn player_drive_update_speed(
        this: &dyn VehicleClass,
        s: &mut dyn PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
        accel: bool,
        reverse: bool,
        dt: f32,
    ) {
        let a = this.automaton();
        let dir_y = a.orientation.get().y;
        let want =
            Self::player_drive_desired_speed(s, p, accel, reverse, dt, dir_y, &|| occupant_is_group(this, 0x4202));
        let mut t = a.rd(|s| s.speed_tween);
        tween_set_desired(&mut t, want, 0.0);
        a.put_speed_tween(t);
    }

    /// The cell `PlayerDriveGetNetwork` computes from a coordinate: `v / 16` rounded with the
    /// 1.5 * 2^23 trick (`(v - 0.5) + 12582912`, ties to even), plus one when `v / 16` is that + 1.
    fn drive_cell(v: f32) -> i32 {
        let q = v * 0.0625f32;
        let i = ((q + -0.5f32) + 12582912.0f32).to_bits().cast_signed();
        let lo = i.wrapping_sub(1262485504);
        let hi = i.wrapping_sub(1262485503);
        if q == hi.to_f32_lossy() { hi } else { lo }
    }

    /// Outside the city, there is no network. Over the cell's networks with flags 0x1f4f and a best path, the lowest altitude below `pos.y + 4` is chosen. A network with flag 0x80000 becomes the found network. Network 0x40341004 also sets found, and any other network uses the terrain altitude.
    /// With no network found, the vehicle is off-road (the flag 0x254 is cleared), when more than 2 below terrain, the previous network's altitude is used. The output is `pos` with the chosen altitude.
    pub fn player_drive_get_network(
        this: &dyn VehicleClass,
        s: &mut dyn PlayerDriveMembers,
        found: &mut bool,
        pos: &Vector3,
        out: Option<&mut Vector3>,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        *found = false;
        let city = ctx().city();
        if !city.location_is_in_bounds(pos.x, pos.z) {
            return None;
        }
        let map = ctx().traffic_network_map();
        let cx = Self::drive_cell(pos.x);
        let cz = Self::drive_cell(pos.z);
        let terrain = city.get_terrain().expect("cISC4City::GetTerrain");
        let ground = terrain.get_altitude(pos.x, pos.z);
        let mut node = map.safe_get_tile_info_at_cell(cx, cz);
        let mut pick: Option<Rc<dyn NetworkOccupantInterface>> = None;
        let mut alt = ground;
        if node.is_some() {
            let me = this.automaton().position.get();
            let mut best = f32::MAX;
            while let Some(n) = node.clone() {
                let occ = tile_info_occupant(&n);
                node = tile_info_next(&n);
                let mut l = *pos;
                let Some(o) = occ else { continue };
                if !o.has_any_network_flag(8015) {
                    continue;
                }
                let Some(pi) = o.get_path_info() else { continue };
                if pi.get_best_path(PathInfoPathType(1), 255, 255, &me, None, None).is_none() {
                    continue;
                }
                let mut h = o.get_altitude(l.x, l.z);
                // The original also stores `h` into `l.y` in the first and third branches; nothing
                // reads `l` after, so the port leaves those dead stores out.
                if pi.snap_point_to_any_path(&mut l, PathInfoPathType(1), None) == -1 {
                } else if o.has_any_network_flag(0x4034_1004) {
                    h = l.y;
                } else if (l.y - pos.y).abs() > (h - pos.y).abs() {
                } else {
                    h = l.y;
                }
                let below = pos.y > h + -4.0f32;
                let better = (best > h) & below;
                if better {
                    pick = Some(o.clone());
                } else {
                    h = best;
                }
                best = h;
            }
            alt = best;
        }
        let mut chosen = None;
        if let Some(o) = pick {
            if o.has_network_flag(0x80000) {
                let old = s.fa0();
                let same = matches!(&old, Some(x) if Rc::as_ptr(x).cast::<()>() == Rc::as_ptr(&o).cast::<()>());
                if !same {
                    s.set_fa0(Some(o.clone()));
                    drop(old);
                }
                *found = true;
            } else if o.has_any_network_flag(0x4034_1004) {
                *found = true;
            } else {
                alt = ground;
            }
            chosen = Some(o);
        } else {
            alt = ground;
            if !s.f254()
                && ground + -2.0f32 > pos.y
                && let Some(o) = s.fa0()
            {
                alt = o.get_altitude(pos.x, pos.z);
                *found = true;
                chosen = Some(o);
            }
        }
        if let Some(out) = out {
            *out = *pos;
            out.y = alt;
        }
        chosen
    }

    /// Adds damage on collision: when `k = dt / params` is above 2 or the impulse is above 0.01,
    /// adds `(len - 0.01) * 2000` (multiplied by `k` from 5 up) to the existing damage,
    /// truncating toward zero.
    pub fn collision_damage(v: &Vector3, k: f32, damage: u32) -> Option<u32> {
        let len = ((v.z * v.z) + ((v.x * v.x) + (v.y * v.y))).sqrt();
        if !(k > 2.0) && !(len > 0.01) {
            return None;
        }
        let d = (len + -0.01f32) * 2000.0f32;
        let add = if k < 5.0 { d } else { k * d };
        Some(cvttss2si_low32(add + damage.to_f32_lossy()))
    }

    /// Speed requested on collision: `clamp(k * (heading · v) + tween, 0, tween)`, where the tween
    /// is the current value of the speed tween.
    pub fn collision_speed(dir: &Vector3, v: &Vector3, k: f32, tween: [f32; 4]) -> f32 {
        let dot = ((dir.x * v.x) + (dir.y * v.y)) + (dir.z * v.z);
        let cur = crate::automata::tween_value(tween);
        let w = (k * dot) + cur;
        let w = if 0.0f32 > w { 0.0 } else { w };
        if cur < w { cur } else { w }
    }

    /// Resolves a collision: applies `collision_damage` to the damage, calls `update_after_damage`,
    /// then sends `collision_speed` to the desired speed and the speed, and sets the acceleration
    /// to 0 when the speed is 0.
    pub fn resolve_collision(
        this: &dyn VehicleClass,
        v: Vector3,
        dt: f32,
        s: &mut dyn PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
    ) {
        let k = dt / p.f[16];
        if let Some(d) = Self::collision_damage(&v, k, s.f70()) {
            s.set_f70(d);
        }
        Self::update_after_damage(this, s, p);
        let a = this.automaton();
        let w = Self::collision_speed(&a.orientation.get(), &v, k, a.rd(|s| s.speed_tween));
        let mut t = a.rd(|s| s.speed_tween);
        tween_set_desired(&mut t, w, 0.0);
        a.put_speed_tween(t);
        s.set_f3c(w);
        if w == 0.0 {
            s.set_f38(0.0);
        }
    }

    /// Updates after damage, from half the limit upward. Below the limit it plays '`udriveit_injured`'.
    /// At the limit it looks up the cell for (x, y) (the y value is passed, its result is unused),
    /// creates an accident (2, 30000) stored as the accident, sets flag 0x8000000, sends callback
    /// message 11 with 1, and plays '`udriveit_crash`'. A new effect replaces the damage effect
    /// (the old one is stopped and released), placed at the position with identity rotation
    /// (the alignment computed is never used), and started.
    pub fn update_after_damage(
        this: &dyn VehicleClass,
        s: &mut dyn PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
    ) {
        let mut fx: Option<Rc<dyn VisualEffectInterface>> = None;
        let dmg = s.f70().to_f32_lossy();
        let lim = p.f[21];
        let half = 0.5f32 * lim;
        if !(half > dmg) {
            let em = ctx().effects_manager();
            if lim > dmg {
                em.create_visual_effect_by_name("udriveit_injured", &mut fx);
            } else {
                let pos = this.automaton().position.get();
                let (mut cx, mut cz) = (0i32, 0i32);
                ctx().city().position_to_cell(pos.x, pos.y, &mut cx, &mut cz);
                let acc = create_accident(this, 2, 30000);
                s.set_f80(acc);
                this.set_automata_flag(0x0800_0000, true);
                this.send_callback_msg(11, 1);
                fx = None;
                em.create_visual_effect_by_name("udriveit_crash", &mut fx);
            }
        }
        let Some(e) = fx else { return };
        if let Some(old) = s.f98() {
            old.stop(VisualEffectTransitionType(0));
            s.set_f98(None);
            drop(old);
        }
        s.set_f98(Some(e.clone()));
        let p = this.automaton().position.get();
        e.set_source_transform(&transform_at(1, 1, [p.x, p.y, p.z]));
        e.start(VisualEffectTransitionType(0));
    }

    /// Picks the first path key whose path snaps `pos` to within less than 4 in y (the snap index goes into `idx`); `pos` is restored after each miss. `key` is the last key tried.
    pub fn choose_path_from_key_array(
        pi: &dyn PathInfoInterface,
        keys: &[u32],
        pos: &mut Vector3,
        key: &mut u32,
        idx: &mut i32,
    ) -> Option<PathInfoPath> {
        if keys.is_empty() {
            return None;
        }
        let save = *pos;
        for &k in keys {
            *key = k;
            if let Some(path) = pi.get_path_by_key(k, None) {
                *idx = pi.snap_point_to_path(pos, Some(&path.points));
                if (pos.y - save.y).abs() < 4.0 {
                    return Some(path);
                }
                *pos = save;
            }
        }
        None
    }

    /// Chooses a new player drive destination: looks at the tile past the exit edge (traffic network
    /// map lookup with the key's low byte) and its occupant's paths from the path position.
    /// It prefers the opposite edge toward the edge of `p`, otherwise any edge (255).
    /// The first key with a path goes to `SetPath(.., true)`.
    pub fn choose_new_player_drive_destination(this: &dyn VehicleClass, p: &Vector3) -> bool {
        let map = ctx().traffic_network_map();
        let t = this.traffic();
        let key = t.rd(|s| s.path_key);
        let cur = t.network_occupant.borrow().clone();
        let Some(tile) =
            map.get_tile_info_at_neighbor_edge(cur.as_ref(), key.trunc::<u8>(), false, PathInfoPathType(1))
        else {
            return false;
        };
        let edge = (key.trunc::<u8>()).wrapping_add(2) & 3;
        let occ = tile_info_occupant(&tile).expect("TileInfo +0x0");
        let pi = occ.get_path_info().expect("cISC4NetworkOccupant::GetPathInfo");
        let mut to = 0u8;
        this.get_edge_from_vector(&occ, p, &mut to, true);
        let start = this.vehicle().path_pos();
        let keys = pi.get_paths_near_start_point(PathInfoPathType(1), &start, edge, to, 4.0);
        let mut chosen = 0u32;
        let mut path = None;
        if let Some(&k) = keys.first() {
            chosen = k;
            path = pi.get_path_by_key(k, None);
        }
        if path.is_none() {
            let keys = pi.get_paths_near_start_point(PathInfoPathType(1), &start, edge, 255, 4.0);
            if let Some(&k) = keys.first() {
                chosen = k;
                path = pi.get_path_by_key(k, None);
            }
        }
        let Some(path) = path else { return false };
        this.set_path(Some(&occ), chosen, Some(&path), true);
        true
    }
}

/// What the player-drive command translation asks of `this`, in call order (the concrete implementation is [`Vehicle::translate_player_drive_commands`]'s `VehicleEnv`).
pub trait VehicleTranslateEnv {
    /// The automata group template, then the first player drive params up the parent chain.
    /// None: the original returns false before anything else.
    fn drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams>;
    /// Checks whether the given automata flag is set.
    fn check_automata_flag(&self, automata_flag: u32) -> bool;
    /// The speed tween (from, to, duration, elapsed).
    fn speed_tween(&self) -> [f32; 4];
    /// The current speed.
    fn fc8(&self) -> f32;
}

struct VehicleEnv<'a>(&'a dyn VehicleClass);

impl VehicleTranslateEnv for VehicleEnv<'_> {
    fn drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams> {
        let mut g = self.0.get_automata_group_template()?;
        loop {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
                return Some(p);
            }
            let parent = g.parent.borrow().clone()?;
            g = parent;
        }
    }
    fn check_automata_flag(&self, automata_flag: u32) -> bool {
        self.0.check_automata_flag(automata_flag)
    }
    fn speed_tween(&self) -> [f32; 4] {
        self.0.automaton().rd(|s| s.speed_tween)
    }
    fn fc8(&self) -> f32 {
        self.0.automaton().rd(|s| s.actual_speed)
    }
}

/// `t < 0 ? 0 : (1 < t ? 1 : t)` as cmpltss/andnps over minss (a NaN stays NaN).
fn clamp01(t: crate::tank::X) -> crate::tank::X {
    use crate::tank::X;
    let m = if 1.0f32 < t.0 { X(1.0) } else { t };
    if t.0 < 0.0 { X(0.0) } else { m }
}

/// Body of the player-drive command translation up to the tail call, steps in order
/// (`p` = the params, `t` = the speed tween):
/// no params: None. a = t.dur > 0 ? clamp01(t.el / t.dur) * (t.to - t.from) + t.from : t.to;
/// rate = the third value, or the second value when
/// (a > 0 and the first drive command >= 0) or (b < 0 and the second drive command >= 0),
/// where b is the same lerp (t.to when t.dur <= 0); k = dt / 1000.
/// If the first drive command >= 0: the acceleration += rate*k; else if the second drive command
/// >= 0: the acceleration -= rate*k; else the acceleration = 0.
/// > turn = flag 0x2000 set ? clamp01(current speed / first value) * (sixth value - fifth value)
/// + fifth value : seventh value.
///   If the fourth drive command >= 0: the angle -= k*turn; else if the angle < 0 it moves back
///   (+= eighth value*k, then min(0, ..)). If the third drive command >= 0: the angle += k*turn;
///   else if the angle > 0 it moves back (-= k*eighth value, then max(0, ..)).
///   Finally the angle is clamped to [-L, L] with L the fourth value when flag 0x2000 is set,
///   else to [-1.5707964, 1.5707964] (the low bound is tested first:
///   `v < lo ? lo : (hi < v ? hi : v)`).
pub fn vehicle_translate_core(
    env: &dyn VehicleTranslateEnv,
    s: &mut dyn crate::helicopter::HeliPlayerDrive,
    dt: f32,
) -> Option<()> {
    use crate::tank::X;
    let p = env.drive_params()?;
    let pf = |off: usize| X(p.f[(off - 8) / 4]);
    let zero = X(0.0);
    let mut rate = pf(0x14);
    let [from, to, dur, el] = env.speed_tween().map(X);
    let a = if dur.0 > 0.0 { clamp01(el / dur) * (to - from) + from } else { to };
    if a.0 > 0.0 && s.f32_at(0xa8) >= 0.0 {
        rate = pf(0x10);
    } else {
        let b = if dur.0 > 0.0 { clamp01(el / dur) * (to - from) + from } else { to };
        if 0.0 > b.0 && s.f32_at(0xac) >= 0.0 {
            rate = pf(0x10);
        }
    }
    let k = X(dt) / X(1000.0);
    if s.f32_at(0xa8) >= 0.0 {
        let v = rate * k + X(s.f32_at(0x38));
        s.set_f32_at(0x38, v.0);
    } else if s.f32_at(0xac) >= 0.0 {
        let v = X(s.f32_at(0x38)) - rate * k;
        s.set_f32_at(0x38, v.0);
    } else {
        s.set_f32_at(0x38, 0.0);
    }
    let turn = if env.check_automata_flag(0x2000) {
        let lo = pf(0x24);
        let r = X(env.fc8()) / pf(0x8);
        clamp01(r) * (pf(0x28) - lo) + lo
    } else {
        pf(0x2c)
    };
    let mut h = X(s.f32_at(0x6c));
    if s.f32_at(0xb4) >= 0.0 {
        h = h - k * turn;
        s.set_f32_at(0x6c, h.0);
    } else if 0.0 > h.0 {
        h = h + pf(0x30) * k;
        s.set_f32_at(0x6c, h.0);
        h = if 0.0 < h.0 { zero } else { h };
        s.set_f32_at(0x6c, h.0);
    }
    if s.f32_at(0xb0) >= 0.0 {
        let v = k * turn + h;
        s.set_f32_at(0x6c, v.0);
    } else if h.0 > 0.0 {
        h = h - k * pf(0x30);
        s.set_f32_at(0x6c, h.0);
        let v = if 0.0 > h.0 { zero } else { h };
        s.set_f32_at(0x6c, v.0);
    }
    let flag = env.check_automata_flag(0x2000);
    let v = s.f32_at(0x6c);
    let (lo, hi) = if flag {
        let hi = pf(0x20).0;
        (-hi, hi)
    } else {
        (f32::from_bits(0xbfc9_0fdb), f32::from_bits(0x3fc9_0fdb))
    };
    let m = if hi < v { hi } else { v };
    s.set_f32_at(0x6c, if v < lo { lo } else { m });
    Some(())
}

impl Vehicle {
    /// Runs [`vehicle_translate_core`] on this. Without the group's drive params it returns false.
    /// Otherwise it tail-calls the command block's translation with the state and dt, and returns
    /// that answer. The state is read through its accessors ([`crate::helicopter::HeliPlayerDrive`]):
    /// the acceleration, the angle, the first through fourth drive commands and the block.
    pub fn translate_player_drive_commands(
        this: &dyn VehicleClass,
        s: &mut dyn crate::helicopter::HeliPlayerDrive,
        dt: f32,
    ) -> bool {
        if vehicle_translate_core(&VehicleEnv(this), s, dt).is_none() {
            return false;
        }
        crate::automata::Automaton::translate_player_drive_commands(s.commands(), dt)
    }
}

impl Vehicle {
    /// Handles entering state 16 (player drive): sets the first counter to 0 and, when
    /// `get_automata_group_template` returns a group, sets the second counter to the first value of the
    /// first player-drive params found up the parent chain, or to 1.0 when none has them. Then
    /// delegates to the traffic automaton's enter-state handler and returns its answer. The state's
    /// first value is read without a null check.
    pub fn handle_enter_state(this: &dyn VehicleClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let st = s.expect("cSC4Vehicle::HandleEnterState: null state (no null test in the original)");
        Self::enter_state_drive_speed(st, || this.get_automata_group_template());
        crate::traffic_automata::TrafficAutomaton::handle_enter_state(this.as_traffic_class(), s)
    }

    /// Up to the delegation: for state id 16, sets the first counter to 0, then calls `group()`
    /// (the automata group template getter). With a group, sets the second counter to the params'
    /// first value up the chain, or 1.0. Other ids: nothing.
    pub fn enter_state_drive_speed(
        st: &RefCell<tAutomataState>,
        group: impl FnOnce() -> Option<Rc<OccupantGroupTemplate>>,
    ) {
        if st.borrow().base().qword_8.trunc::<u32>() != 16 {
            return;
        }
        let pd = |f: &mut dyn FnMut(&mut crate::automata::AutomataStatePlayerDrive)| {
            let mut b = st.borrow_mut();
            f(b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>()
                .expect("state 16 is tAutomataStatePlayerDrive"));
        };
        pd(&mut |d| d.value_40 = 0.0);
        let Some(mut g) = group() else { return };
        let v = loop {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
                break p.f[0];
            }
            let parent = g.parent.borrow().clone();
            match parent {
                Some(up) => g = up,
                None => break 1.0,
            }
        };
        pd(&mut |d| d.value_44 = v);
    }
}

/// The overrides that receive the command block from `DoPlayerDriveTick` in automata.rs, with the
/// state's acceleration and angle synced in `f38` / `f6c`. Members of the state: the acceleration
/// and the angle (floats), four arrays of 13 floats each, two arrays of 13 bytes each, and two
/// arrays of 13 ints each. These are all the members the translation and the automaton's
/// translation touch. Any other member of the state is not in the block, and no caller of this
/// view reads it.
impl crate::helicopter::HeliPlayerDrive for crate::automata::PlayerDriveCommands {
    fn f32_at(&self, off: usize) -> f32 {
        match off {
            0x38 => self.speed,
            0x6c => self.steering_angle,
            0xa8..=0xd8 if off % 4 == 0 => self.press_times[(off - 0xa8) / 4],
            0xdc..=0x10c if off % 4 == 0 => self.previous_press_times[(off - 0xdc) / 4],
            0x1bc..=0x1ec if off % 4 == 0 => self.repeat_delay[(off - 0x1bc) / 4],
            0x1f0..=0x220 if off % 4 == 0 => self.repeat_timer[(off - 0x1f0) / 4],
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (f32) is not in the slot 128 command block"),
        }
    }
    fn set_f32_at(&mut self, off: usize, v: f32) {
        match off {
            0x38 => self.speed = v,
            0x6c => self.steering_angle = v,
            0xa8..=0xd8 if off % 4 == 0 => self.press_times[(off - 0xa8) / 4] = v,
            0xdc..=0x10c if off % 4 == 0 => self.previous_press_times[(off - 0xdc) / 4] = v,
            0x1bc..=0x1ec if off % 4 == 0 => self.repeat_delay[(off - 0x1bc) / 4] = v,
            0x1f0..=0x220 if off % 4 == 0 => self.repeat_timer[(off - 0x1f0) / 4] = v,
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (f32) is not in the slot 128 command block"),
        }
    }
    fn u32_at(&self, off: usize) -> u32 {
        match off {
            0x154..=0x184 if off % 4 == 0 => self.repeat_limit[(off - 0x154) / 4].cast_unsigned(),
            0x188..=0x1b8 if off % 4 == 0 => self.repeat_count[(off - 0x188) / 4].cast_unsigned(),
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (u32) is not in the slot 128 command block"),
        }
    }
    fn set_u32_at(&mut self, off: usize, v: u32) {
        match off {
            0x154..=0x184 if off % 4 == 0 => self.repeat_limit[(off - 0x154) / 4] = v.cast_signed(),
            0x188..=0x1b8 if off % 4 == 0 => self.repeat_count[(off - 0x188) / 4] = v.cast_signed(),
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (u32) is not in the slot 128 command block"),
        }
    }
    fn u8_at(&self, off: usize) -> u8 {
        match off {
            0x110..=0x11c => self.short_press[off - 0x110],
            0x224..=0x230 => self.active[off - 0x224],
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (u8) is not in the slot 128 command block"),
        }
    }
    fn set_u8_at(&mut self, off: usize, v: u8) {
        match off {
            0x110..=0x11c => self.short_press[off - 0x110] = v,
            0x224..=0x230 => self.active[off - 0x224] = v,
            _ => unreachable!("tAutomataStatePlayerDrive +{off:#x} (u8) is not in the slot 128 command block"),
        }
    }
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands {
        self
    }
}

#[cfg(test)]
mod tests_following;

// =============================================================================================
// Ficha R-O0-01b (Automata-2): the rest of the vehicle manager (the interface lookup, the class
// ID lookup, handle new building, AddAutomaton, DoAnimationTick and the destructor), as functions
// over the manager's parts (the automata manager part and the traffic automata manager part) so
// they do not depend on how the assembled object is laid out.
// =============================================================================================

/// The building property holding the vehicle groups that `HandleNewBuilding` dispatches (Uint32 array).
pub const PROP_BUILDING_VEHICLE_GROUPS: u32 = 0xe9ae_e3da;
/// The building property holding the count per group (Uint8 array).
pub const PROP_BUILDING_VEHICLE_COUNTS: u32 = 0xe9ae_e3db;
/// The group `HandleNewBuilding` dispatches for a building of profile 1 without groups.
pub const VEHICLE_PROFILE_GROUP: u32 = 0x4206;

/// Creates the vehicle automaton for `AddAutomaton`: a pooled allocation from the vehicle
/// allocator, then construction with the vehicle manager and `key`, as the `AutomatonInterface` it keeps.
/// The assembled leaf [`crate::automata_leaves::SC4VehicleCom`] is built with `key` through the
/// automaton and traffic automaton chain, ending in `Vehicle::new` and its tail
/// `Vehicle::construct`. No constructor in the chain stores the manager. Unlike the original
/// game, the pool allocation is the `Rc` allocation.
fn new_vehicle_automaton(key: &PersistResourceKey) -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4VehicleCom::with_key(*key)
}

/// Query interface for the vehicle manager: the CLSID 0xa98f9d3b gives `this` (at offset 0) with `AddRef`. Any other IID goes to the automata manager's query interface, using the subobject offset.
pub fn vehicle_manager_query_interface(automata: &crate::automata::AutomataManager, iid: u32) -> Option<usize> {
    if iid == crate::automata_com_director::CLSID_VEHICLE_MANAGER {
        automata.add_ref();
        return Some(0);
    }
    automata.query_interface(iid)
}

/// Returns the CLSID of the vehicle manager: 0xa98f9d3b.
pub fn vehicle_manager_get_gz_clsid() -> u32 {
    crate::automata_com_director::CLSID_VEHICLE_MANAGER
}

/// Destructor: nothing of its own. The traffic automata manager part and the fields are dropped.
/// Unlike the original game, nothing releases the cell view here (only Shutdown does). In this
/// port its `Rc` is dropped with the object.
pub fn vehicle_manager_drop_note() {}

/// Handles a new building: [`vehicle_manager_handle_new_building_with`] with `DispatchResponseAutomata` (the traffic automata manager's implementation, which this class does not override). At the end, the traffic automata manager's `HandleNewBuilding` is tail-called and its answer returned.
pub fn vehicle_manager_handle_new_building(
    automata: &crate::automata::AutomataManager,
    traffic: &crate::traffic_automata::TrafficAutomataManager,
    b: Option<&Rc<dyn BuildingOccupantInterface>>,
) -> bool {
    vehicle_manager_handle_new_building_with(
        automata,
        b,
        &mut |group, occ, count, spawn, realistic_group_allowed, flags| {
            traffic.dispatch_response_automata(group, Some(occ), count, spawn, realistic_group_allowed, flags);
        },
        &|b| traffic.handle_new_building(b),
    )
}

/// Dispatches one vehicle group on an occupant: group, occupant, count, spawn, realistic-group flag and flags.
type BuildingDispatch<'a> = dyn FnMut(u32, &Rc<dyn OccupantInterface>, u32, bool, u8, u32) + 'a;
/// The base `HandleNewBuilding` answer for a building.
type BuildingBase<'a> = dyn Fn(Option<&Rc<dyn BuildingOccupantInterface>>) -> bool + 'a;

/// The body of the new-building handler over the manager's fields (maximum, count, random
/// source), `dispatch` and `base` (the tail call):
/// - The building's occupant, its holder, and the properties [`PROP_BUILDING_VEHICLE_GROUPS`]
///   then [`PROP_BUILDING_VEHICLE_COUNTS`], all looked up before any test.
/// - With groups: their value and their u32 reference. With counts: their value, their u8
///   reference and their count. Then the groups' count. If not 0: for each group `i`, stop once
///   the count has reached the maximum (unsigned >=). The count is `counts[i]` while the u8
///   reference is present and `i` is below the counts' count, otherwise 1. Dispatch `group[i]`
///   with the occupant (asked again per group), count, true, 5, 2. Continue while the groups'
///   count, re-read after each dispatch, is above `i + 1`.
/// - Without groups, with a count of 0, or when the maximum stopped the loop before its first
///   dispatch: a building whose profile's first field is 1, with the count below the maximum,
///   draws a uniform random double. When the chance (from the tuning parameters) is >= the draw
///   (never for NaN), it dispatches [`VEHICLE_PROFILE_GROUP`] on the first occupant: count 1,
///   spawn false, f15 8, flags 2.
///   Then `base(b)` is called and its answer returned. The building, the holder and the u32
///   reference are not tested; a missing one panics here.
pub fn vehicle_manager_handle_new_building_with(
    m: &crate::automata::AutomataManager,
    b: Option<&Rc<dyn BuildingOccupantInterface>>,
    dispatch: &mut BuildingDispatch<'_>,
    base: &BuildingBase<'_>,
) -> bool {
    let below_max = || (m.rd(|s| s.automata_count).cast_unsigned()) < (m.effective_max_count().cast_unsigned());
    let bo = b.expect("cISC4BuildingOccupant* (the original does not test)");
    let occ = bo.as_occupant();
    let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
    let groups = holder.get_property(PROP_BUILDING_VEHICLE_GROUPS);
    let counts = holder.get_property(PROP_BUILDING_VEHICLE_COUNTS);
    let mut try_profile = true;
    if let Some(groups) = groups {
        let gv = groups.get_property_value_mut();
        let gp = gv.uint32_values();
        // The counts' variant stays alive with its bytes (the property holds it in the original).
        let cv = counts.as_ref().map(|c| c.get_property_value_mut());
        let cp: Option<Vec<u8>> = cv.as_ref().map(|v| v.uint8_values());
        if gv.get_count() != 0 {
            let mut i: u64 = 0;
            let mut dispatched = false;
            loop {
                if !below_max() {
                    try_profile = !dispatched;
                    break;
                }
                let count = cp.as_ref().and_then(|c| c.get(i.wrap::<usize>()).copied()).unwrap_or(1);
                let group = gp[i.wrap::<usize>()];
                let o = bo.as_occupant();
                dispatch(group, &o, u32::from(count), true, 5, 2);
                i += 1;
                dispatched = true;
                if gv.get_count() <= i.trunc::<u32>() {
                    try_profile = false;
                    break;
                }
            }
        }
    }
    if try_profile && bo.get_building_profile().purpose == 1 && below_max() {
        let draw = m.random.borrow_mut().random_double_uniform();
        let chance = f64::from(with_tuning_params(|t| t.float_180));
        if chance >= draw {
            dispatch(VEHICLE_PROFILE_GROUP, &occ, 1, false, 8, 2);
        }
    }
    base(b)
}

/// Adds an automaton: [`vehicle_manager_add_automaton_with`] with the vehicle constructor seam and the automata manager's `AddAutomaton`.
pub fn vehicle_manager_add_automaton(
    automata: &crate::automata::AutomataManager,
    this: &dyn AutomataManagerInterface,
    a: Option<&Rc<dyn AutomatonInterface>>,
) -> bool {
    vehicle_manager_add_automaton_with(automata, a, &new_vehicle_automaton, &|a| automata.add_automaton(this, Some(a)))
}

/// If the count has reached the maximum (unsigned >=), returns false and makes nothing.
/// Otherwise makes a null automaton here (a vehicle built with this manager and key (0, 0, 0)).
/// Then tail-calls the automata manager's add-automaton function with it and returns its answer.
pub fn vehicle_manager_add_automaton_with(
    m: &crate::automata::AutomataManager,
    a: Option<&Rc<dyn AutomatonInterface>>,
    new_vehicle: &dyn Fn(&PersistResourceKey) -> Rc<dyn AutomatonInterface>,
    base: &dyn Fn(&Rc<dyn AutomatonInterface>) -> bool,
) -> bool {
    let made;
    let a = if let Some(a) = a {
        a
    } else {
        if m.rd(|s| s.automata_count).cast_unsigned() >= m.effective_max_count().cast_unsigned() {
            return false;
        }
        made = new_vehicle(&PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        &made
    };
    base(a)
}

/// Runs the animation tick: [`vehicle_manager_do_animation_tick_with`] with the traffic automata manager's `DoAnimationTick`.
pub fn vehicle_manager_do_animation_tick(
    traffic: &crate::traffic_automata::TrafficAutomataManager,
    hooks: &dyn TrafficManagerVirtuals,
    this: &dyn AutomataManagerInterface,
    ticks: u32,
    dt: f32,
) -> bool {
    vehicle_manager_do_animation_tick_with(this, ticks, dt, &|t, d| traffic.do_animation_tick(hooks, t, d))
}

/// Runs the traffic tick (direct call, its answer dropped), then `UpdateCameraFollow(dt)` (tail-called with the saved dt). Returns true. The animation tick's caller in the automata manager's `DoMessage` drops the answer.
pub fn vehicle_manager_do_animation_tick_with(
    this: &dyn AutomataManagerInterface,
    ticks: u32,
    dt: f32,
    traffic_tick: &dyn Fn(u32, f32) -> bool,
) -> bool {
    traffic_tick(ticks, dt);
    this.update_camera_follow(dt);
    true
}
// End of card R-O0-01b (code; the tests are in tests_vehicle_manager_tick).

#[cfg(test)]
mod tests_vehicle_manager_tick;

// =============================================================================================
// Ficha R-O0-01a (Automata-2): VehicleManager (Init, Shutdown, the two DoMessage,
// HandleFundsChanged, HandleTuningParametersChanged, HandleRenderPropertiesChanged,
// GetEdgeDensityCurve, GetMaxAutosPerSecond) and the Vehicle player drive and collision
// functions (CanDriveOnCell, GetPlayerDriveLotIntersection, Check2DIntersection,
// RestrictPlayerDrivePosition, HandleCollision, the trivial slots and the destructor).
// =============================================================================================

use crate::automata::AutomataManager;
use crate::pedestrian::{PedestrianManagerThis, render_max_count};
use crate::traffic_automata::{TrafficAutomataManager, TrafficManagerVirtuals};
use framework::message2::{MessageRef, TargetRef};

/// The notifications registered on Init and removed on Shutdown, in order.
pub const VEHICLE_MANAGER_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::ExemplarChanged,
    msg::PostViewZoom,
    msg::PostViewRotate,
    msg::NightEnded,
    msg::NightStarted,
    msg::DayNight,
    msg::FundsChanged,
];
/// 0xc53d10aa: data1 0xa998d30b reloads the tuning parameters.
pub const MSG_VEHICLE_TUNING: u32 = <msg::ExemplarChanged as MessageId>::ID;
/// The tuning exemplar instance that `DoMessage` compares data1 with.
pub const VEHICLE_TUNING_RELOAD: u32 = 0xa998_d30b;
/// 0xa6b79601 and 0xa6b79611: drop the camera follow when it lost its state 16.
pub const MSG_VEHICLE_CAMERA_A: u32 = <msg::PostViewZoom as MessageId>::ID;
pub const MSG_VEHICLE_CAMERA_B: u32 = <msg::PostViewRotate as MessageId>::ID;
/// 0xc9da96e8: ShowHeadlights(false, true) on every automaton.
pub const MSG_HEADLIGHTS_OFF: u32 = <msg::NightEnded as MessageId>::ID;
/// 0xc9da96e9: ShowHeadlights(true, true) on every automaton.
pub const MSG_HEADLIGHTS_ON: u32 = <msg::NightStarted as MessageId>::ID;
/// 0x44778234: the 24 hour clock's day/night change.
pub const MSG_HOUR_CHANGED: u32 = <msg::DayNight as MessageId>::ID;
/// 0x0772fad4: `HandleFundsChanged`.
pub const MSG_FUNDS_CHANGED: u32 = <msg::FundsChanged as MessageId>::ID;
/// `HandleFundsChanged`: the health department and its line item.
pub const DEPT_HEALTH: u32 = 0xaa53_8cb3;
pub const LINE_ITEM_HEALTH: u32 = 0xea56_549e;
/// `HandleFundsChanged`: the education department and its line item.
pub const DEPT_EDUCATION: u32 = 0x4a53_8cc6;
pub const LINE_ITEM_EDUCATION: u32 = 0x4a56_54ba;
/// The controller template of the hospitals (the EngineString built in place, "`ambulance_out`").
pub const AMBULANCE_TEMPLATE_NAME: &str = "ambulance_out";
/// Template names for the school bus generators (four entries).
pub const SCHOOL_BUS_GENERATOR_TEMPLATE_NAMES: [&str; 4] = ["hs_bus_in", "hs_bus_out", "k6_bus_in", "k6_bus_out"];
/// Float value index that `HandleRenderPropertiesChanged` reads directly (record 12, 0x48 bytes per record; the pedestrian manager reads 13).
pub const RENDER_FLOAT_VEHICLE_DENSITY: u32 = 12;
/// The render properties' integer value lookup, read inline (record 13).
pub const RENDER_INT_VEHICLE_ZOOM: u32 = 13;

/// The message server (`SL::spMS2`), as pedestrian.rs.
fn vm_sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Message handling for the automata manager is `AutomataManager::do_message_gz`.
fn automata_manager_do_message_gz(m: &AutomataManager, msg: &mut Message) -> bool {
    m.do_message_gz(msg)
}

/// The 24-hour clock service, read once and null-checked in `DoMessage`. `DoMessage` compares its `GetVisualTimeMode` with 1 and 2.
fn sp24_hour_clock() -> Option<Rc<dyn TwentyFourHourClockInterface>> {
    ctx().try_clock_24_hour()
}

/// The vehicle behind an automaton of the vehicle manager's list. All of this manager's automata
/// are vehicles; anything else is a broken invariant.
fn automaton_as_vehicle(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn VehicleClass> {
    crate::automata::automaton_class_of(a)
        .and_then(|c| c.as_vehicle())
        .expect("cSC4VehicleManager: an automaton that is not a cSC4Vehicle (the original calls slot 183 anyway)")
}

/// The layers the constructor pushes onto the layer list, in order.
pub const VEHICLE_MANAGER_LAYERS: [u32; 10] = [1, 2, 3, 5, 4, 7, 6, 8, 9, 10];
/// Exemplar type, stored in the constructor (the default group is stored alongside it).
pub const VEHICLE_MANAGER_EXEMPLAR_TYPE: u32 = 0x16;
pub const VEHICLE_MANAGER_DEFAULT_GROUP: u32 = 0x4002;
/// Set to 0.2 by the constructor (1045220557 = 0.2f).
pub const VEHICLE_MANAGER_FB40: f32 = f32::from_bits(0x3e4c_cccd);

/// The vehicle manager: a traffic automata manager plus the automata frequency cell view.
/// Its constructor is defined elsewhere: it passes the struct as `this` to the traffic part
/// (the edge density and max autos per second methods are overridden here).
pub struct VehicleManager {
    /// The base automata manager part of the struct.
    pub automata: Rc<AutomataManager>,
    /// The part that handles traffic automata, after the base manager part.
    pub traffic: TrafficAutomataManager,
    /// The automata frequency marked-cell view (debug view; shutdown ends it).
    pub frequency_cell_view:
        RefCell<Option<Rc<crate::view_input_control_automata_debug::AutomataFrequencyMarkedCellView>>>,
    /// `this` (the COM faces of `manager_leaves`: the interface lookup hands out the object itself).
    pub(crate) me: std::rc::Weak<Self>,
}

impl VehicleManager {
    /// Constructs the vehicle manager. The traffic automata manager part comes built first (its
    /// `base` is `automata` seen as the automata manager base). Then the members: the frequency
    /// cell view is set to none; the exemplar type is 0x16 and the default group is 0x4002, stored
    /// in one 64-bit store; the class ID of the automata it creates is 0x896e714a; two adjacent
    /// values are set to 1; the layer list gets [`VEHICLE_MANAGER_LAYERS`] pushed back (each node's
    /// payload is the layer and elapsed 0.0); the list's begin is index 0; the value is 0.2. The
    /// object's edge density curve, max autos per second, and commotion multiplier methods: the
    /// object passes itself as `this` to the traffic part's methods that call them.
    pub fn new(automata: Rc<AutomataManager>, mut traffic: TrafficAutomataManager) -> Rc<Self> {
        automata.put_exemplar_type(VEHICLE_MANAGER_EXEMPLAR_TYPE);
        automata.put_default_group(VEHICLE_MANAGER_DEFAULT_GROUP);
        automata.put_default_clsid(IID_VEHICLE);
        // This exists only in Avenue: the live-play vehicle cap (crate::no_fade::vehicle_cap) at
        // runtime.
        automata.put_no_fade_cap(true);
        traffic.put_default_path_type(1);
        traffic.put_default_travel_type(1);
        {
            let mut layers = traffic.layers.borrow_mut();
            for layer in VEHICLE_MANAGER_LAYERS {
                layers.push(crate::traffic_automata::LayerUpdate { layer, elapsed: 0.0 });
            }
        }
        traffic.put_current_layer(0);
        traffic.put_crime_density_scale(VEHICLE_MANAGER_FB40);
        let vm = Rc::new_cyclic(|me: &std::rc::Weak<VehicleManager>| {
            // The traffic part's `(*this)->slot` calls go to this object's vtable.
            let this: std::rc::Weak<dyn AutomataManagerInterface> = me.clone();
            traffic.me = Some(this);
            VehicleManager { automata, traffic, frequency_cell_view: RefCell::new(None), me: me.clone() }
        });
        VEHICLE_MANAGERS.with(|s| s.publish(&vm));
        vm
    }

    /// Init: if already initialized, returns true. Otherwise runs the traffic automata manager's
    /// `Init`. Then, with the message service, registers the object itself for the seven
    /// [`VEHICLE_MANAGER_NOTIFICATIONS`] in order. Then runs the tuning-parameters-changed and
    /// render-properties-changed handlers. Returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if self.automata.rd(|s| s.initialized) {
            return true;
        }
        self.traffic.init(this);
        if let Some(ms) = vm_sl_ms2() {
            VEHICLE_MANAGER_NOTIFICATIONS.add(&*ms, target);
        }
        this.handle_tuning_parameters_changed();
        this.handle_render_properties_changed();
        true
    }

    /// Shutdown: if not initialized, returns true. Otherwise shuts down and releases the cell view
    /// when there is one, and clears it. With the message service, removes the seven notifications
    /// in Init's order. Then runs the traffic automata manager's `Shutdown`. Returns true.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if !self.automata.rd(|s| s.initialized) {
            return true;
        }
        let view = self.frequency_cell_view.borrow_mut().take();
        if let Some(view) = view {
            view.shutdown();
            drop(view);
        }
        if let Some(ms) = vm_sl_ms2() {
            VEHICLE_MANAGER_NOTIFICATIONS.remove(&*ms, target);
        }
        self.traffic.shutdown(this);
        true
    }

    /// Hands the message straight to the base automata manager's handler.
    pub fn do_message(&self, m: &mut Message) -> bool {
        automata_manager_do_message_gz(&self.automata, m)
    }

    /// Shows or hides the headlights (on, fade) on every automaton of the automata list, in order.
    fn show_all_headlights(&self, on: bool, fade: bool) {
        let list = self.automata.automata.borrow().clone();
        for a in &list {
            automaton_as_vehicle(a).show_headlights(on, fade);
        }
    }

    /// Handles a message by type:
    /// - Headlights on or off: shows the headlights on the list (on or off), with the second flag set.
    /// - Vehicle tuning: reads the tuning parameters from the message (the second data value is dropped). When the first data value is the reload value, reads the tuning parameters again and, if a city exists, notifies the vehicle, pedestrian, aircraft and watercraft managers (each checked for presence, then called), the city situation manager, and the traffic network map when present.
    /// - Hour changed: with the hour clock, hour 0 while the clock is in state 2 shows headlights on (second flag off); hour 1 while it is in state 1 shows them off.
    /// - Camera: when a followed automaton is set and no camera change is in progress, a null state lookup on it clears the camera follow.
    /// - Funds changed: handles the funds change.
    ///   Always returns the base automata manager's answer.
    pub fn do_message_2(&self, this: &dyn AutomataManagerInterface, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::NightStarted(_) => self.show_all_headlights(true, true),
            msg::NightEnded(_) => self.show_all_headlights(false, true),
            msg::ExemplarChanged(_) => {
                let d1 = msg.get_data(1).trunc::<u32>();
                let _ = msg.get_data(2);
                if d1 == VEHICLE_TUNING_RELOAD {
                    crate::automata::read_tuning_parameters();
                    if let Some(city) = ctx().try_city() {
                        if city.get_vehicle_manager().is_some() {
                            city.get_vehicle_manager().expect("GetVehicleManager").handle_tuning_parameters_changed();
                        }
                        if city.get_pedestrian_manager().is_some() {
                            city.get_pedestrian_manager()
                                .expect("GetPedestrianManager")
                                .handle_tuning_parameters_changed();
                        }
                        if city.get_aircraft_manager().is_some() {
                            city.get_aircraft_manager().expect("GetAircraftManager").handle_tuning_parameters_changed();
                        }
                        if city.get_watercraft_manager().is_some() {
                            city.get_watercraft_manager()
                                .expect("GetWatercraftManager")
                                .handle_tuning_parameters_changed();
                        }
                        if city.get_city_situation_manager().is_some() {
                            city.get_city_situation_manager()
                                .expect("GetCitySituationManager")
                                .handle_tuning_parameters_changed();
                        }
                    }
                    let map = self.automata.traffic_network.borrow().clone();
                    if let Some(map) = map {
                        map.handle_tuning_parameters_changed();
                    }
                }
            }
            msg::DayNight(_) => {
                if let Some(clock) = sp24_hour_clock() {
                    let d2 = msg.get_data(2).trunc::<i32>();
                    if d2 == 0 {
                        if clock.get_visual_time_mode().0 == 2 {
                            self.show_all_headlights(true, false);
                        }
                    } else if d2 == 1 && clock.get_visual_time_mode().0 == 1 {
                        self.show_all_headlights(false, false);
                    }
                }
            }
            msg::PostViewZoom(_) | msg::PostViewRotate(_) => {
                if let Some(cf) = crate::automata::cam_follow()
                    && !crate::automata::camera_changing()
                    && cf.find_state(16).is_none()
                {
                    this.set_camera_follow(None);
                }
            }
            msg::FundsChanged(_) => {
                self.handle_funds_changed();
            }
            _ => {}
        });
        self.automata.do_message_2(this, msg)
    }

    /// Responds to a funds change. Without a city, returns true. With a city, fetches the residential and budget simulators; without either, returns true.
    /// Looks up the ambulance controller template in the script system. If found, every hospital's controller of that template is activated, funded locally by the health department when its percentage is above zero (a NaN percentage does not count).
    /// Then every school has the four school-bus generator controllers, looked up by name, activated the same way with the education department.
    /// Each occupant's property holder is re-queried for each department call. Returns true.
    pub fn handle_funds_changed(&self) -> bool {
        let city = ctx().city();
        let res = city.get_residential_simulator();
        let budget = city.get_budget_simulator();
        let (Some(res), Some(budget)) = (res, budget) else { return true };
        let ss = self.automata.script_system.borrow().clone().expect("cSC4AutomataManager +0xaf8 (not tested)");
        let funded =
            |dept: &Option<Rc<dyn DepartmentBudgetInterface>>, occ: &Rc<dyn OccupantInterface>, line: u32| -> bool {
                let dept = dept.as_ref().expect("GetDepartmentBudget (the original does not test it)");
                if !dept.is_locally_funded_object_in_department(occ.as_property_holder().as_ref(), line) {
                    return false;
                }
                dept.get_local_funding_percent(occ.as_property_holder().as_ref(), line).0 > 0.0
            };
        if let Some(tpl) = ss.get_controller_template(&EngineString::from_str(AMBULANCE_TEMPLATE_NAME)) {
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            res.get_hospital_buildings(&mut list, None);
            let dept = budget.get_department_budget(DEPT_HEALTH);
            for occ in list {
                let on = funded(&dept, &occ, LINE_ITEM_HEALTH);
                let cm =
                    self.automata.controller_manager.borrow().clone().expect("cSC4AutomataManager +0xb00 (not tested)");
                if let Some(c) = cm.get_controller_by_template(Some(&occ), Some(&tpl)) {
                    c.activate(on);
                }
            }
        }
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        res.get_school_buildings(&mut list, None);
        let dept = budget.get_department_budget(DEPT_EDUCATION);
        for occ in list {
            let on = funded(&dept, &occ, LINE_ITEM_EDUCATION);
            for name in SCHOOL_BUS_GENERATOR_TEMPLATE_NAMES {
                let cm =
                    self.automata.controller_manager.borrow().clone().expect("cSC4AutomataManager +0xb00 (not tested)");
                if let Some(c) = cm.get_controller_by_name(Some(&occ), &EngineString::from_str(name)) {
                    c.activate(on);
                }
            }
        }
        true
    }

    /// Applies a tuning change: sets the max count of the tuning parameters, then copies the tuning parameters' byte field into this manager's own byte field. Returns true.
    pub fn handle_tuning_parameters_changed<H: PedestrianManagerThis + ?Sized>(&self, this: &H) -> bool {
        // The live-play cap is applied at runtime (AutomataManager::no_fade_cap).
        this.set_max_count(with_tuning_params(|t| t.int_params[0]).cast_signed());
        self.automata.put_min_zoom(with_tuning_params(|t| t.bytes_154[0]));
        true
    }

    /// Without render properties, returns true. Otherwise runs the render-properties handler with the zoom and rotation from the view utilities.
    pub fn handle_render_properties_changed<H: PedestrianManagerThis + ?Sized>(&self, this: &H) -> bool {
        let Some(rp) = ctx().try_render_properties() else { return true };
        self.handle_render_properties_changed_with(this, &*rp, &|| {
            let (mut zoom, mut rotation) = (0, 0);
            ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
            (zoom, rotation)
        })
    }

    /// Sets the max count of the tuning parameters from the render max count for 12.0, rounded to the nearest integer with ties to even as the pedestrian manager does.
    /// Sets the byte field to the low byte of 13 + 255, then notifies the view zoom change with the zoom and -1. Returns true.
    pub fn handle_render_properties_changed_with<H: PedestrianManagerThis + ?Sized>(
        &self,
        this: &H,
        rp: &dyn RenderPropertiesInterface,
        zoom_and_rotation: &dyn Fn() -> (i32, i32),
    ) -> bool {
        let count = with_tuning_params(|t| t.int_params[0]);
        // The live-play cap is applied at runtime (AutomataManager::no_fade_cap).
        this.set_max_count(render_max_count(count, rp.float_value(RENDER_FLOAT_VEHICLE_DENSITY)));
        self.automata.put_min_zoom(rp.int_value(RENDER_INT_VEHICLE_ZOOM).wrapping_add(255).trunc::<u8>());
        let (zoom, _rotation) = zoom_and_rotation();
        this.handle_view_zoom_changed(zoom, -1);
        true
    }

    /// Returns the edge density curve: for layers 1 and 7, the curve from the tuning parameters; for other layers, delegates to the traffic automata manager.
    pub fn get_edge_density_curve(&self, layer: u32) -> u32 {
        if layer == 1 || layer == 7 {
            return 0x30;
        }
        self.traffic.get_edge_density_curve(layer)
    }

    /// Returns the max autos per second: for layers 1 and 7, the float from the tuning parameters; for other layers, delegates to the traffic automata manager.
    pub fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        if layer == 1 || layer == 7 {
            return with_tuning_params(|t| t.float_50);
        }
        self.traffic.get_max_autos_per_second(layer)
    }
}

/// Overrides the trailing traffic-manager virtuals: the first two are defined on this manager, the third is not overridden.
impl TrafficManagerVirtuals for VehicleManager {
    fn get_edge_density_curve(&self, layer: u32) -> u32 {
        VehicleManager::get_edge_density_curve(self, layer)
    }
    fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        VehicleManager::get_max_autos_per_second(self, layer)
    }
    /// Not overridden here: the commotion multiplier comes from the traffic automata manager.
    fn get_commotion_multiplier(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, layer: u32) -> f32 {
        self.traffic.get_commotion_multiplier(occ.expect("GetCommotionMultiplier: null occupant"), layer)
    }
}

/// The vehicle's traffic automata manager accessor returns this vehicle manager. Every call goes to the traffic automata manager part, with this object as `this`, so its virtuals in this range come back here. Nothing else in this set is overridden.
impl TrafficAutomataManagerOps for VehicleManager {
    fn is_traffic_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        TrafficAutomataManagerOps::is_traffic_automaton(&self.traffic, a)
    }
    fn get_clock_multiplier(&self, layer: u32) -> f32 {
        TrafficAutomataManagerOps::get_clock_multiplier(&self.traffic, layer)
    }
    fn get_edge_density(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: Option<&Rc<av_iface::TrafficNetworkMap_TileInfo>>,
        layer: u32,
        density: f32,
        out: &mut [[f32; 4]; 4],
    ) {
        self.traffic.get_edge_density(
            self,
            occ,
            &**tile.expect("TileInfo (the original does not test)"),
            layer,
            density,
            out,
        );
    }
    fn get_edge_density_multiplier(&self, layer: u32) -> f64 {
        self.traffic.get_edge_density_multiplier(self, layer)
    }
    fn as_traffic(&self, a: &Rc<dyn AutomatonInterface>) -> Rc<dyn crate::traffic_automata::TrafficAutomatonOps> {
        TrafficAutomataManagerOps::as_traffic(&self.traffic, a)
    }
    fn get_default_path_type(&self, a: &dyn crate::traffic_automata::TrafficAutomatonOps) -> u32 {
        TrafficAutomataManagerOps::get_default_path_type(&self.traffic, a)
    }
    fn create_accident(
        &self,
        occupant: &Rc<dyn OccupantInterface>,
        radius: i32,
        time: u32,
    ) -> Rc<RefCell<crate::traffic_automata::TrafficEffect>> {
        TrafficAutomataManagerOps::create_accident(&self.traffic, occupant, radius, time)
    }
    fn create_effect(
        &self,
        x: i32,
        z: i32,
        radius: i32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Rc<RefCell<crate::traffic_automata::TrafficEffect>> {
        TrafficAutomataManagerOps::create_effect(&self.traffic, x, z, radius, occupant)
    }
    fn stop_effect(&self, effect: &Rc<RefCell<crate::traffic_automata::TrafficEffect>>) -> bool {
        TrafficAutomataManagerOps::stop_effect(&self.traffic, effect)
    }
}

/// Calls the base automaton's collide tick non-virtually.
fn automaton_do_collide_tick(this: &dyn VehicleClass, dt: f32) -> bool {
    this.automaton().do_collide_tick(this.as_class(), dt)
}

/// Posts a message of this type with an empty payload to the message service.
fn vm_post_message2(msg_type: u32) {
    let ms2 = vm_sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg_type, 0, 0, 0, 0, None, &svc);
}

/// The message posted when a vehicle collides with another automaton.
pub const MSG_VEHICLE_COLLISION: u32 = <msg::VehicleCollision as MessageId>::ID;
/// The crash behavior (`GetBehavior` compared with 0x14, PushState(0x14, ..)).
pub const VEHICLE_BEHAVIOR_CRASH: u32 = 0x14;
/// Duration of the crash state pushed on a collision.
pub const VEHICLE_CRASH_TIME: f32 = 5000.0;
/// Automaton flag set on collision to mark the vehicle as crashed.
pub const VEHICLE_CRASHED_FLAG: u32 = 0x1000_0000;
/// `CanDriveOnCell`: the occupant type of the power poles asked per cell (0x2890d4de) and of the
/// occupant that blocks a cell (0x6a11bd2b), the network flags of a drivable tile (0x1f4f).
pub const CAN_DRIVE_POLE_TYPE: u32 = 0x2890_d4de;
pub const CAN_DRIVE_BLOCKING_TYPE: u32 = 0x6a11_bd2b;
pub const CAN_DRIVE_NETWORK_FLAGS: u32 = 0x1f4f;
/// PowerPoleOccupantInterface (the interface lookup 0xa8c86142 in `CanDriveOnCell`).
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c8_6142;
/// Building size (bounding box diagonal) above which a lot cannot be driven on.
pub const CAN_DRIVE_MAX_BUILDING_SIZE: f32 = 10.0;
/// Step taken back off a boundary that the player-drive lot walk crosses forward.
pub const LOT_INTERSECTION_BACKOFF: f32 = -0.1;

/// The calls made to the can-drive check, in order, so the lot walk can be tested with fakes. [`RealCanDriveOnCell`] is the real implementation.
pub trait CanDriveOnCellCalls {
    /// `SL::spTerrain` CellHasWater(x, z).
    fn cell_has_water(&self, x: u32, z: u32) -> bool;
    /// `SL::spOccupantManager` GetOccupantsByStandardCityCells(list, &cell, &cell,
    /// [`CAN_DRIVE_POLE_TYPE`], -1): None when it fails; else, per occupant in order, the cell of
    /// its PowerPoleOccupantInterface (the interface lookup [`IID_POWER_POLE_OCCUPANT`], `GetCell`), or None.
    fn pole_cells(&self, x: i32, z: i32) -> Option<Vec<Option<(i32, i32)>>>;
    /// Looks up the tile info at cell (x, z) of the traffic network map and its occupant: true
    /// when both are there (the next three calls are on that occupant).
    fn tile_network_occupant(&self, x: i32, z: i32) -> bool;
    /// HasAnyNetworkFlag(mask) of the tile's occupant.
    fn net_has_any_network_flag(&self, mask: u32) -> bool;
    /// `IsSupportPylonPresent()` of the tile's occupant.
    fn net_is_support_pylon_present(&self) -> bool;
    /// GetAltitude(x, z) of the tile's occupant.
    fn net_altitude(&self, x: f32, z: f32) -> f32;
    /// `SL::spTerrain` GetAltitude(x, z).
    fn terrain_altitude(&self, x: f32, z: f32) -> f32;
    /// `SL::spOccupantManager` GetFirstOccupantByStandardCityCell(occ&, x, z, type).
    fn first_occupant_at(&self, x: i32, z: i32, ty: u32) -> bool;
    /// The lot manager's slot 5 GetLot(x, z, false): true when there is a lot (the next calls are on it).
    fn lot_at(&self, x: i32, z: i32) -> bool;
    /// `GetState()` of the lot.
    fn lot_state(&self) -> u32;
    /// `GetZoneType()` of the lot.
    fn lot_zone_type(&self) -> i32;
    /// The bounds of the lot's building, if it has one: its occupant's bounding box min and max, with the bounds starting at min (1, 1, 1) and max (0, 0, 0).
    fn lot_building_bounds(&self) -> Option<([f32; 3], [f32; 3])>;
}

/// The game's [`CanDriveOnCellCalls`]: the SL globals and the lot manager `CanDriveOnCell` gets.
pub struct RealCanDriveOnCell<'a> {
    pub lot_manager: Option<&'a Rc<dyn LotManager>>,
    net: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    lot: RefCell<Option<Rc<dyn LotInterface>>>,
}

impl<'a> RealCanDriveOnCell<'a> {
    pub fn new(lot_manager: Option<&'a Rc<dyn LotManager>>) -> Self {
        Self { lot_manager, net: RefCell::new(None), lot: RefCell::new(None) }
    }
}

impl CanDriveOnCellCalls for RealCanDriveOnCell<'_> {
    fn cell_has_water(&self, x: u32, z: u32) -> bool {
        ctx().terrain().cell_has_water(x, z)
    }
    fn pole_cells(&self, x: i32, z: i32) -> Option<Vec<Option<(i32, i32)>>> {
        let om = ctx().occupant_manager();
        let cell = [x, z];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&cell),
            Some(&cell),
            CAN_DRIVE_POLE_TYPE,
            0xffff_ffff,
        ) {
            return None;
        }
        Some(
            list.iter()
                .map(|o| {
                    let pole = o.as_power_pole_occupant()?;
                    let (mut px, mut pz) = (0, 0);
                    pole.get_cell(&mut px, &mut pz);
                    Some((px, pz))
                })
                .collect(),
        )
    }
    fn tile_network_occupant(&self, x: i32, z: i32) -> bool {
        let map = ctx().traffic_network_map();
        let occ = map.safe_get_tile_info_at_cell(x, z).and_then(|t| tile_info_occupant(&t));
        let found = occ.is_some();
        *self.net.borrow_mut() = occ;
        found
    }
    fn net_has_any_network_flag(&self, mask: u32) -> bool {
        self.net.borrow().as_ref().expect("tile occupant").has_any_network_flag(mask)
    }
    fn net_is_support_pylon_present(&self) -> bool {
        self.net.borrow().as_ref().expect("tile occupant").is_support_pylon_present()
    }
    fn net_altitude(&self, x: f32, z: f32) -> f32 {
        self.net.borrow().as_ref().expect("tile occupant").get_altitude(x, z)
    }
    fn terrain_altitude(&self, x: f32, z: f32) -> f32 {
        ctx().terrain().get_altitude(x, z)
    }
    fn first_occupant_at(&self, x: i32, z: i32, ty: u32) -> bool {
        let om = ctx().occupant_manager();
        let mut occ = None;
        om.get_first_occupant_by_standard_city_cell(&mut occ, x, z, ty)
    }
    fn lot_at(&self, x: i32, z: i32) -> bool {
        let lot = self
            .lot_manager
            .expect("CanDriveOnCell: null lot manager (the original does not test it)")
            .get_lot(x, z, false);
        let found = lot.is_some();
        *self.lot.borrow_mut() = lot;
        found
    }
    fn lot_state(&self) -> u32 {
        self.lot.borrow().as_ref().expect("lot").get_state().0
    }
    fn lot_zone_type(&self) -> i32 {
        self.lot.borrow().as_ref().expect("lot").get_zone_type()
    }
    fn lot_building_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let b = self.lot.borrow().as_ref().expect("lot").get_building()?;
        let (mut lo, mut hi) = ([1.0f32, 1.0, 1.0], [0.0f32, 0.0, 0.0]);
        b.as_occupant().get_bounding_box(&mut lo, &mut hi);
        Some((lo, hi))
    }
}

/// Whether the cell at (x, z) can be driven on, using the given lot manager, cell counts and the point (fx, fz) inside it. Delegates to [`can_drive_on_cell_with`] over the global city state.
pub fn can_drive_on_cell(
    x: i32,
    z: i32,
    lm: Option<&Rc<dyn LotManager>>,
    cells_x: u32,
    cells_z: u32,
    fx: f32,
    fz: f32,
) -> bool {
    can_drive_on_cell_with(x, z, cells_x, cells_z, fx, fz, &RealCanDriveOnCell::new(lm))
}

/// Whether a cell can be driven on:
/// - Outside the city (a negative cell, or at or beyond the counts) or on water: false.
/// - A power pole on this very cell (checked among the cell's occupants): false. A pole on another cell does not count.
/// - A road tile with an occupant carrying any of the flags 0x1f4f: true when there is no support pylon. With one, true unless its altitude at (fx, fz) is more than 1.0 above the terrain (NaN drives).
/// - Otherwise, an occupant of type 0x6a11bd2b on the cell: false. No lot: true. A lot in state 2..4 must have zone type 7 and a building no bigger than 10.0 (the bounding box diagonal, from summed squared extents); no building drives. Any other state drives.
pub fn can_drive_on_cell_with(
    x: i32,
    z: i32,
    cells_x: u32,
    cells_z: u32,
    fx: f32,
    fz: f32,
    c: &dyn CanDriveOnCellCalls,
) -> bool {
    if (x | z) < 0 || (x.cast_unsigned()) >= cells_x || (z.cast_unsigned()) >= cells_z {
        return false;
    }
    if c.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) {
        return false;
    }
    if let Some(poles) = c.pole_cells(x, z) {
        let mut on_cell = false;
        for p in poles {
            if let Some((px, pz)) = p
                && px == x
                && pz == z
            {
                on_cell = true;
            }
        }
        if on_cell {
            return false;
        }
    }
    if c.tile_network_occupant(x, z) && c.net_has_any_network_flag(CAN_DRIVE_NETWORK_FLAGS) {
        if !c.net_is_support_pylon_present() {
            return true;
        }
        let h = c.net_altitude(fx, fz);
        let ground = c.terrain_altitude(fx, fz) + 1.0;
        return !(h > ground);
    }
    if c.first_occupant_at(x, z, CAN_DRIVE_BLOCKING_TYPE) {
        return false;
    }
    if !c.lot_at(x, z) {
        return true;
    }
    let state = c.lot_state().cast_signed();
    if !(2..=4).contains(&state) {
        return true;
    }
    if c.lot_zone_type() != 7 {
        return false;
    }
    let Some((lo, hi)) = c.lot_building_bounds() else { return true };
    let dy = hi[1] - lo[1];
    let dx = hi[0] - lo[0];
    let dz = hi[2] - lo[2];
    let size = (dz * dz + (dy * dy + dx * dx)).sqrt();
    !(size > CAN_DRIVE_MAX_BUILDING_SIZE)
}

/// The cell containing world coordinate v, with cells 16 units wide: the floor of v / 16, computed by rounding with the float magic-number trick and correcting the case where that rounding lands exactly on the value.
fn player_drive_cell(v: f32) -> i32 {
    let t = v * 0.0625;
    let bits = ((t + -0.5) + 12_582_912.0f32).to_bits().cast_signed();
    let r = bits.wrapping_sub(0x4b40_0000);
    let r1 = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if t == r1.to_f32_lossy() { r1 } else { r }
}

impl Vehicle {
    /// The bumped tick does nothing and returns false.
    pub fn do_bumped_tick(_this: &dyn VehicleClass, _dt: f32) -> bool {
        false
    }

    /// Collide tick: defers to the automaton's collide tick.
    pub fn do_collide_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        automaton_do_collide_tick(this, dt)
    }

    /// The vehicle class identifier, 0x896e714a.
    pub fn get_gzclsid() -> u32 {
        IID_VEHICLE
    }

    /// Returns the vehicle's path history.
    pub fn get_path_history(&self) -> &RefCell<VecDeque<PathNode>> {
        &self.path_history
    }

    /// Returns the vehicle's own path position, not the traffic automaton's.
    pub fn get_path_pos(&self) -> Vector3 {
        self.path_pos()
    }

    /// Intersects the horizontal segment (x1, c.y, z1)-(x2, c.y, z2) with the sphere (c, r). `self` is unused. Zero hits gives 0. With two hits, the second point is considered first, then the first; each point closer to `c` than the best so far (squared distance, strict improvement) replaces the best point and distance. Returns the hit count.
    #[allow(clippy::too_many_arguments)]
    pub fn check_2d_intersection(
        x1: f32,
        z1: f32,
        x2: f32,
        z2: f32,
        c: &Vector3,
        r: f32,
        out: &mut Vector3,
        best: &mut f32,
    ) -> u8 {
        let a = Vector3 { x: x1, y: c.y, z: z1 };
        let b = Vector3 { x: x2, y: c.y, z: z2 };
        let mut p1 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut p2 = p1;
        let n = Self::line_intersects_sphere(&a, &b, c, r, &mut p1, &mut p2);
        if n == 0 {
            return 0;
        }
        let dist = |p: &Vector3| {
            let dx = p.x - c.x;
            let dy = p.y - c.y;
            let dz = p.z - c.z;
            ((dx * dx + dy * dy) + dz * dz).sqrt()
        };
        if n == 2 {
            let d = dist(&p2);
            if *best > d {
                *best = d;
                *out = p2;
            }
        }
        let d = dist(&p1);
        if *best > d {
            *best = d;
            *out = p1;
        }
        n
    }

    /// Restricts a player-drive move to the lot it reaches. The lot manager comes from the city. If the move from `from` to `to` is longer than the automaton orientation epsilon, looks up the lot at the cell of `to`; if there is none, nothing changes.
    /// Otherwise the lot's rectangle corners give four edges (bottom, right, top, left). Each is intersected with the sphere of radius equal to the move length around `from`, starting with the best distance at the maximum float. `to` is moved to the closest hit.
    pub fn restrict_player_drive_position(_this: &dyn VehicleClass, from: &Vector3, to: &mut Vector3) {
        let city = ctx().city();
        let lm = city.get_lot_manager();
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let dz = to.z - from.z;
        let len = ((dx * dx + dy * dy) + dz * dz).sqrt();
        if !(len > KF_AUTOMATON_ORIENTATION_EPSILON) {
            return;
        }
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(to.x, to.z, &mut cx, &mut cz);
        let Some(lot) = lm.expect("GetLotManager (not tested)").get_lot(cx, cz, false) else { return };
        let mut rc = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rc);
        let (mut x0, mut z0, mut x1, mut z1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        city.cell_corner_to_position(rc.x1, rc.y1, &mut x0, &mut z0);
        city.cell_corner_to_position(rc.x2 + 1, rc.y2 + 1, &mut x1, &mut z1);
        let mut best = f32::MAX;
        Self::check_2d_intersection(x0, z0, x1, z0, from, len, to, &mut best);
        Self::check_2d_intersection(x1, z0, x1, z1, from, len, to, &mut best);
        Self::check_2d_intersection(x1, z1, x0, z1, from, len, to, &mut best);
        Self::check_2d_intersection(x0, z1, x0, z0, from, len, to, &mut best);
    }

    /// Finds where a player-drive move crosses non-drivable lot boundaries: takes the lot manager and cell counts from the city, then runs the lot intersection walk with the can-drive check.
    pub fn get_player_drive_lot_intersection(
        _this: &dyn VehicleClass,
        from: &Vector3,
        to: &Vector3,
        hit: &mut [f32; 2],
        normal: &mut [f32; 2],
    ) -> bool {
        let city = ctx().city();
        let lm = city.get_lot_manager();
        let cells_x = city.cell_count_x().cast_unsigned();
        let cells_z = city.cell_count_z().cast_unsigned();
        Self::lot_intersection_with(from, to, hit, normal, &mut |x, z, fx, fz| {
            can_drive_on_cell(x, z, lm.as_ref(), cells_x, cells_z, fx, fz)
        })
    }

    /// Walks the grid from `from`'s cell toward `to`'s, returning true when a non-drivable cell blocks the way (setting the hit point and normal) and false when `to`'s cell is reached unobstructed.
    /// Both points' cells come from [`player_drive_cell`]. If both are in the same cell, returns false when `from`'s cell is not drivable or `to`'s cell is drivable, as written.
    /// Otherwise each step finds the next x and next z cell boundary along the line and takes whichever is nearer. The z-boundary crossing uses dz rather than dx; this is a known bug kept on purpose.
    /// The cell entered is checked with the last computed crossing point, which starts at (dx, dz). If blocked by an x step, the hit is (x boundary, crossing z) with normal (-sx, 0); for a z step, the hit is (crossing x, z boundary) with normal (0, -sz). Walking in the negative direction pushes the crossed coordinate a further -0.1.
    pub fn lot_intersection_with(
        from: &Vector3,
        to: &Vector3,
        hit: &mut [f32; 2],
        normal: &mut [f32; 2],
        can_drive: &mut dyn FnMut(i32, i32, f32, f32) -> bool,
    ) -> bool {
        let x0 = player_drive_cell(from.x);
        let z0 = player_drive_cell(from.z);
        let x1 = player_drive_cell(to.x);
        let z1 = player_drive_cell(to.z);
        if x0 == x1 && z0 == z1 {
            return false;
        }
        if !can_drive(x0, z0, from.x, from.z) {
            return false;
        }
        if can_drive(x1, z1, to.x, to.z) {
            return false;
        }
        let sx = if x0 > x1 { -1 } else { 1 };
        let sz = if z0 > z1 { -1 } else { 1 };
        let dx = to.x - from.x;
        let dz = to.z - from.z;
        let nx = i32::from(x0 > x1) + sx;
        let nz = i32::from(z0 > z1) + sz;
        let (mut cx, mut cz) = (x0, z0);
        let (mut px, mut pz) = (dx, dz);
        let mut x_moving = x0 != x1;
        let mut z_done = z0 == z1;
        let mut tz = f32::MAX;
        loop {
            let mut tx = tz;
            if x_moving {
                px = (nx.wrapping_add(cx) << 4).to_f32_lossy();
                tx = (px - from.x) / dx;
                pz = dz * tx + from.z;
            }
            if !z_done {
                pz = (nz.wrapping_add(cz) << 4).to_f32_lossy();
                tz = (pz - from.z) / dz;
                px = dz * tz + from.x;
            }
            if tz > tx {
                cx += sx;
                if !can_drive(cx, cz, px, pz) {
                    hit[0] = px;
                    hit[1] = dz * tx + from.z;
                    normal[0] = (-sx).to_f32_lossy();
                    normal[1] = 0.0;
                    if x0 <= x1 {
                        hit[0] += LOT_INTERSECTION_BACKOFF;
                    }
                    return true;
                }
            } else {
                cz += sz;
                if !can_drive(cx, cz, px, pz) {
                    hit[0] = dx * tz + from.x;
                    hit[1] = pz;
                    normal[0] = 0.0;
                    normal[1] = (-sz).to_f32_lossy();
                    if z0 <= z1 {
                        hit[1] += LOT_INTERSECTION_BACKOFF;
                    }
                    return true;
                }
            }
            x_moving = cx != x1;
            z_done = cz == z1;
            tz = f32::MAX;
            if z_done && cx == x1 {
                return false;
            }
        }
    }

    /// Handles a collision with another automaton. Without one, returns true.
    /// Otherwise posts the collision message. If the vehicle is already in the crash state, returns true.
    /// Otherwise picks a random direction from a generator seeded by the clock, adds half of it to the heading, and normalizes the heading. Sets the crashed flag, then pushes the crash state with the crash time and returns that result.
    pub fn handle_collision(
        this: &dyn VehicleClass,
        other: Option<&Rc<dyn AutomatonInterface>>,
        _at: &Vector3,
    ) -> bool {
        if other.is_none() {
            return true;
        }
        vm_post_message2(MSG_VEHICLE_COLLISION);
        if this.get_behavior() == VEHICLE_BEHAVIOR_CRASH {
            return true;
        }
        let mut rng = framework::random::Random::new(0xffff_ffff);
        let d = ::av_scene3d::utilities::random_direction3(&mut rng);
        let h = this.automaton().orientation.get();
        let x = d[0] * 0.5 + h.x;
        let y = d[1] * 0.5 + h.y;
        let z = 0.5 * d[2] + h.z;
        let inv = 1.0f32 / ((x * x + y * y) + z * z).sqrt();
        this.automaton().orientation.set(Vector3 { x: x * inv, y: y * inv, z: inv * z });
        this.set_automata_flag(VEHICLE_CRASHED_FLAG, true);
        this.push_state(VEHICLE_BEHAVIOR_CRASH, None, VEHICLE_CRASH_TIME, true, 0, 0, None)
    }
}

/// Drops the vehicle: first its path history, then its two headlight models are released, then the base automaton. The motion blur models are cleared by shutdown; here their handles simply drop with the struct.
impl Drop for Vehicle {
    fn drop(&mut self) {
        self.path_history.get_mut().clear();
        self.headlight_model_b.get_mut().take();
        self.headlight_model_a.get_mut().take();
    }
}
// End of card R-O0-01a (code; the tests are in tests_player_drive_intersection).

// The player-drive tick, the off-road player-drive tick and the collision check. Each returns its boolean result and passes the real time step on to the base tick.

use crate::automata::{AutomataOBB, AutomataStatePlayerDrive};
use crate::automata_scripts::AutomataPlayerDriveParams;
use framework::cast::*;

/// Length of one player-drive substep, in ms.
const DRIVE_SUBSTEP: f32 = 33.0;
/// Radius used when the car looks for road paths near its start point on getting back onto a road.
const DRIVE_PATH_RADIUS: f32 = 16.0;
/// Blend weight of one third used in `blended_heading`.
/// Largest height difference allowed for a snapped point.
/// The lane change ray uses 5.0 and 0.8.
const DRIVE_SNAP_HEIGHT: f32 = 4.0;
const DRIVE_LANE_RAY: f32 = 5.0;
const DRIVE_LANE_TOLERANCE: f32 = 0.8;
/// Velocity scale for the drive particle: 1000.0.
/// Lava damage multiplier: 3.0.
const DRIVE_PARTICLE_SPEED: f32 = 1000.0;
const DRIVE_LAVA_DAMAGE: f32 = 3.0;
/// Slide factors along a lot edge in the off-road tick: 0.9 is the minimum usable length, and 1.1 scales the component across the edge.
const DRIVE_SLIDE_MIN: f32 = 0.9;
const DRIVE_SLIDE_REFLECT: f32 = 1.1;
/// Margin by which the collision query box is grown on each side (24.0).
const COLLISION_MARGIN: f32 = 24.0;
/// Mass ratio at or above which the heavier vehicle wins a collision outright.
const COLLISION_HEAVY: f32 = 2.0;
/// ID of the volcano disaster manager, which the drive tick queries for lava height.
const VOLCANO_MANAGER_ID: u32 = 0xc4c9_0997;
/// The AEMS events of the drive: 18 reverse, 5 and 16 off-road (engine/skid), 7 crash.
const AEMS_REVERSE: u32 = 18;
const AEMS_OFF_ROAD: u32 = 5;
const AEMS_SKID: u32 = 16;
const AEMS_CRASH: u32 = 7;
/// The automaton flags: 0x2000 "was off the road", 0x20 cleared after each on-road move.
const FLAG_OFF_ROAD: u32 = 0x2000;
const FLAG_MOVED: u32 = 0x20;

/// tAutomataStatePlayerDrive behind its shared cell: every member access borrows the cell only for
/// that access. Port layout: the original passes the raw pointer to everything it calls; holding a
/// `RefCell` borrow across those calls (`SendCallbackMessage` listeners, effects, `SetPath`) would
/// panic when one of them reads the state again, so no borrow outlives one member.
pub struct PlayerDriveCell<'a>(pub &'a Rc<RefCell<tAutomataState>>);

impl PlayerDriveCell<'_> {
    /// One short access to the state (state 16 is a tAutomataStatePlayerDrive).
    pub fn with<R>(&self, f: impl FnOnce(&mut AutomataStatePlayerDrive) -> R) -> R {
        let mut b = self.0.borrow_mut();
        f(b.as_state_mut::<AutomataStatePlayerDrive>().expect("state 16 is tAutomataStatePlayerDrive"))
    }
}

impl PlayerDriveMembers for PlayerDriveCell<'_> {
    fn f38(&self) -> f32 {
        self.with(|s| s.speed_38)
    }
    fn set_f38(&mut self, v: f32) {
        self.with(|s| s.speed_38 = v);
    }
    fn f3c(&self) -> f32 {
        self.with(|s| s.speed)
    }
    fn set_f3c(&mut self, v: f32) {
        self.with(|s| s.speed = v);
    }
    fn f70(&self) -> u32 {
        self.with(|s| s.damage)
    }
    fn set_f70(&mut self, v: u32) {
        self.with(|s| s.damage = v);
    }
    fn set_f80(&mut self, v: Rc<RefCell<crate::traffic_automata::TrafficEffect>>) {
        // The old value is released after the borrow ends (its drop may run other code).
        let old = self.with(|s| s.accident.replace(v));
        drop(old);
    }
    fn f98(&self) -> Option<Rc<dyn VisualEffectInterface>> {
        self.with(|s| s.damage_effect.clone())
    }
    fn set_f98(&mut self, v: Option<Rc<dyn VisualEffectInterface>>) {
        let old = self.with(|s| std::mem::replace(&mut s.damage_effect, v));
        drop(old);
    }
    fn fa0(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.with(|s| s.network.clone())
    }
    fn set_fa0(&mut self, v: Option<Rc<dyn NetworkOccupantInterface>>) {
        let old = self.with(|s| std::mem::replace(&mut s.network, v));
        drop(old);
    }
    fn fa8(&self) -> f32 {
        self.with(|s| s.command_press_times[0])
    }
    fn fac(&self) -> f32 {
        self.with(|s| s.command_press_times[1])
    }
    fn f254(&self) -> bool {
        self.with(|s| s.speed_flag != 0)
    }
}

fn arr3(v: [f32; 3]) -> Vector3 {
    Vector3 { x: v[0], y: v[1], z: v[2] }
}

/// Steers the orientation by `angle` around the y axis, using the sine and cosine of the angle and a rotation matrix product. The `* 0.0` terms are kept on purpose, since they determine the sign of zero and NaN propagation.
pub fn drive_heading(o: Vector3, angle: f32) -> Vector3 {
    let (s, c) = framework::x86_libm::sincosf(angle);
    let c0 = c * 0.0;
    let s0 = s * 0.0;
    let y0 = o.y * 0.0;
    Vector3 {
        x: (s + c0) * o.z + ((c - s0) * o.x + y0),
        y: (c0 + s0) * o.z + ((c0 - s0) * o.x + o.y),
        z: (s0 + c) * o.z + ((c0 - s) * o.x + y0),
    }
}

/// Substep count: the ceiling of `dt / 33`. It rounds `0.5 + q` to an integer with the bias trick, then subtracts one if that result already equals `q`.
pub fn drive_substeps(dt: f32) -> u32 {
    let q = dt / DRIVE_SUBSTEP;
    let bits = ((0.5f32 + q) + 12_582_912.0f32).to_bits();
    let r = bits.wrapping_sub(0x4b40_0000);
    let r1 = bits.wrapping_add(0xb4bf_ffff);
    if q == (r1.cast_signed()).to_f32_lossy() { r1 } else { r }
}

/// Floor of `q`, computed the same way: round `-0.5 + q` to an integer with the bias trick, and add one if that result already equals `q`.
pub fn drive_floor(q: f32) -> i32 {
    let bits = ((-0.5f32 + q) + 12_582_912.0f32).to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if q == hi.to_f32_lossy() { hi } else { lo }
}

/// Heading for one on-road substep: the path segment `p[i+1] - p[i]` run through [`blended_heading`]. If the segment is too short, the previous heading is used, and if that is still uninitialised, `(0, 0, 1)`.
fn drive_segment_heading(d: Vector3, prev: Vector3) -> Vector3 {
    match blended_heading(d, prev) {
        Some(h) => h,
        None if is_uninit(&prev) => Vector3 { x: 0.0, y: 0.0, z: 1.0 },
        None => prev,
    }
}

/// The point a lane change aims at: a unit vector to the left or right of the orientation, scaled to 5.0 and added to the orientation rather than the position. This is kept deliberately.
fn drive_lane_target(o: Vector3, left: bool) -> Vector3 {
    let (mut x, mut y, mut z) = if left { (o.z, -0.0f32, -o.x) } else { (-o.z, 0.0f32, o.x) };
    let inv = 1.0f32 / ((x * x + y * y) + z * z).sqrt();
    x *= inv;
    y *= inv;
    z *= inv;
    let l2 = (x * x + y * y) + z * z;
    if l2 > 0.0 {
        let k = DRIVE_LANE_RAY / l2.sqrt();
        x *= k;
        y *= k;
        z *= k;
    }
    Vector3 { x: x + o.x, y: y + o.y, z: z + o.z }
}

/// The calls `DoPlayerDriveTick`, `DoPlayerDriveOffRoadTick` and `DoCollisionCheck` make outside the
/// vehicle's members: the slots on `this`, the direct calls to the other Vehicle /
/// Automaton functions and the services. The game's object is `dyn VehicleClass` (below);
/// the tests drive the bodies with a double.
pub trait VehicleDriveHost {
    /// The vehicle's members.
    fn vd(&self) -> &Vehicle;
    /// `GetState()`.
    fn vd_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>>;
    /// `GetAutomataGroup()` and its parents up to one with drive params.
    fn vd_drive_params(&self) -> Option<AutomataPlayerDriveParams>;
    fn vd_base_tick(&self, dt: f32) -> bool;
    fn vd_get_network(
        &self,
        s: &mut dyn PlayerDriveMembers,
        found: &mut bool,
        pos: &Vector3,
        out: Option<&mut Vector3>,
    ) -> Option<Rc<dyn NetworkOccupantInterface>>;
    fn vd_update_speed(
        &self,
        s: &mut dyn PlayerDriveMembers,
        p: &AutomataPlayerDriveParams,
        accel: bool,
        reverse: bool,
        dt: f32,
    );
    fn vd_resolve_collision(&self, v: Vector3, k: f32, s: &mut dyn PlayerDriveMembers, p: &AutomataPlayerDriveParams);
    fn vd_update_after_damage(&self, s: &mut dyn PlayerDriveMembers, p: &AutomataPlayerDriveParams);
    fn vd_choose_new_destination(&self, p: &Vector3) -> bool;
    /// `SL::AEMS()` `StartSound` / slot 6 `EndSound`.
    fn vd_aems(&self, start: bool, event: u32);
    /// StartNamedEffects("haze", 0, true) / slot 45 StopNamedEffects("haze", 0).
    fn vd_haze(&self, start: bool);
    /// `SendCallbackMessage`.
    fn vd_send_callback(&self, event: u32, payload: u32);
    /// `CheckAutomataFlag` / slot 30 `SetAutomataFlag`.
    fn vd_check_flag(&self, automata_flag: u32) -> bool;
    fn vd_set_flag(&self, automata_flag: u32, on: bool);
    /// MoveTo(pos, dir).
    fn vd_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]);
    /// SetPath(occ, key, path, true).
    fn vd_set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>);
    /// GetEdgeFromVector(occ, v, edge, true).
    fn vd_edge_from_vector(&self, occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8);
    /// Interpolates along the path for distance `dist` from `start` into `out`, with the path, the
    /// index, and `trailer_distance` as the remainder.
    fn vd_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool;
    /// `GetActualSpeed()`.
    fn vd_actual_speed(&self) -> f32;
    /// Remove(false).
    fn vd_remove(&self);
    /// FindState(id) is not null.
    fn vd_find_state(&self, id: u32) -> bool;
    /// `DoPlayerDriveOffRoadTick`.
    fn vd_off_road_tick(
        &self,
        step: f32,
        s: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        p: &AutomataPlayerDriveParams,
        net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool;
    /// `DoCollisionCheck`.
    fn vd_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool;
    /// `GetPlayerDriveLotIntersection`.
    fn vd_lot_intersection(&self, from: &Vector3, to: &Vector3, hit: &mut [f32; 2], normal: &mut [f32; 2]) -> bool;
    /// Returns the automaton's bounding box, as implemented by the base automaton.
    fn vd_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]);
    /// `SL::spOccupantManager` GetOccupantsByBBox(list, lo, hi, 0xc7cc75f1, 5).
    fn vd_occupants_in_box(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]) -> bool;
    /// `SL::spOccupantManager` ReleaseOccupantList(list).
    fn vd_release_occupant_list(&self, list: &mut Vec<Rc<dyn OccupantInterface>>);
    /// `occ == this + 8` (the vehicle's own OccupantInterface).
    fn vd_is_self(&self, occ: &Rc<dyn OccupantInterface>) -> bool;
    /// Oriented bounding box of this vehicle (when `other` is None) or of `other`, built with zero offset and scale 1.0.
    fn vd_obb(&self, other: Option<&Rc<dyn AutomatonInterface>>) -> AutomataOBB;
    /// ShouldCollide(other).
    fn vd_should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool;
    /// `this` as the AutomatonInterface the original hands to the other car's `HandleCollision`.
    fn vd_me(&self) -> Option<Rc<dyn AutomatonInterface>>;
}

impl VehicleDriveHost for dyn VehicleClass + '_ {
    fn vd(&self) -> &Vehicle {
        self.vehicle()
    }
    fn vd_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.get_state()
    }
    fn vd_drive_params(&self) -> Option<AutomataPlayerDriveParams> {
        let mut g = self.get_automata_group_template()?;
        loop {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
                return Some(p);
            }
            let up = g.parent.borrow().clone()?;
            g = up;
        }
    }
    fn vd_base_tick(&self, dt: f32) -> bool {
        self.automaton().do_player_drive_tick(self.as_class(), dt)
    }
    fn vd_get_network(
        &self,
        s: &mut dyn PlayerDriveMembers,
        found: &mut bool,
        pos: &Vector3,
        out: Option<&mut Vector3>,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Vehicle::player_drive_get_network(self, s, found, pos, out)
    }
    fn vd_update_speed(
        &self,
        s: &mut dyn PlayerDriveMembers,
        p: &AutomataPlayerDriveParams,
        accel: bool,
        reverse: bool,
        dt: f32,
    ) {
        Vehicle::player_drive_update_speed(self, s, p, accel, reverse, dt);
    }
    fn vd_resolve_collision(&self, v: Vector3, k: f32, s: &mut dyn PlayerDriveMembers, p: &AutomataPlayerDriveParams) {
        Vehicle::resolve_collision(self, v, k, s, p);
    }
    fn vd_update_after_damage(&self, s: &mut dyn PlayerDriveMembers, p: &AutomataPlayerDriveParams) {
        Vehicle::update_after_damage(self, s, p);
    }
    fn vd_choose_new_destination(&self, p: &Vector3) -> bool {
        Vehicle::choose_new_player_drive_destination(self, p)
    }
    fn vd_aems(&self, start: bool, event: u32) {
        let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS");
        if start {
            a.start_sound(AEMSEvents_AEMSEventType(event));
        } else {
            a.end_sound(AEMSEvents_AEMSEventType(event));
        }
    }
    fn vd_haze(&self, start: bool) {
        let name = EngineString::from_str("haze");
        if start {
            self.start_named_effects(&name, VisualEffectTransitionType(0), true);
        } else {
            self.stop_named_effects(&name, VisualEffectTransitionType(0));
        }
    }
    fn vd_send_callback(&self, event: u32, payload: u32) {
        crate::automata::AutomatonClass::send_callback_msg(self, event, payload);
    }
    fn vd_check_flag(&self, automata_flag: u32) -> bool {
        self.check_automata_flag(automata_flag)
    }
    fn vd_set_flag(&self, automata_flag: u32, on: bool) {
        self.set_automata_flag(automata_flag, on);
    }
    fn vd_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.move_to(Some(pos), Some(dir));
    }
    fn vd_set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>) {
        TrafficAutomatonClass::set_path(self, occ, key, path, true);
    }
    fn vd_edge_from_vector(&self, occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8) {
        self.get_edge_from_vector(occ, v, edge, true);
    }
    fn vd_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool {
        // This call is the traffic automaton's in every vtable: the full call, with the path and
        // index being the defaults and the remainder `trailer_distance`.
        let t = self.traffic();
        let mut rem = self.vehicle().trailer_distance();
        let r = t.interpolate_along_path(
            self.as_traffic_class(),
            dist,
            start,
            out,
            Some(&t.path_index),
            None,
            Some(&mut rem),
        );
        self.vehicle().put_trailer_distance(rem);
        r
    }
    fn vd_actual_speed(&self) -> f32 {
        self.get_actual_speed()
    }
    fn vd_remove(&self) {
        self.remove(false);
    }
    fn vd_find_state(&self, id: u32) -> bool {
        self.find_state(id).is_some()
    }
    fn vd_off_road_tick(
        &self,
        step: f32,
        s: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        p: &AutomataPlayerDriveParams,
        net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        self.do_player_drive_off_road_tick(step, s, dist, p, net)
    }
    fn vd_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool {
        self.do_collision_check(v, k)
    }
    fn vd_lot_intersection(&self, from: &Vector3, to: &Vector3, hit: &mut [f32; 2], normal: &mut [f32; 2]) -> bool {
        self.player_drive_lot_intersection(from, to, hit, normal)
    }
    fn vd_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        self.automaton().get_bounding_box(lo, hi);
    }
    fn vd_occupants_in_box(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]) -> bool {
        let om = ctx().occupant_manager();
        om.get_occupants_by_b_box(list, Some(lo), Some(hi), VEHICLE_OCCUPANT_TYPE, 5)
    }
    fn vd_release_occupant_list(&self, list: &mut Vec<Rc<dyn OccupantInterface>>) {
        let om = ctx().occupant_manager();
        om.release_occupant_list(list);
    }
    fn vd_is_self(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        match self.as_occupant() {
            Some(me) => Rc::as_ptr(&me).cast::<()>() == Rc::as_ptr(occ).cast::<()>(),
            None => false,
        }
    }
    fn vd_obb(&self, other: Option<&Rc<dyn AutomatonInterface>>) -> AutomataOBB {
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        match other {
            None => AutomataOBB::new(self.as_class(), &zero, 1.0),
            Some(o) => AutomataOBB::new(&*crate::automata::automaton_class(o), &zero, 1.0),
        }
    }
    fn vd_should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
        crate::automata::AutomatonClass::should_collide(self, other)
    }
    fn vd_me(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me_automaton()
    }
}

impl Vehicle {
    /// Runs one player-drive tick for this vehicle; see [`do_player_drive_tick_with`].
    pub fn do_player_drive_tick(this: &dyn VehicleClass, dt: f32) -> bool {
        Self::do_player_drive_tick_with(this, dt)
    }

    /// Runs one drive tick. Returns false if there is no drive state or no group of drive parameters. Returns true at once if damage exceeds the parameters' limit.
    /// Sound 18 plays while the speed tween is negative and stops otherwise. The base tick runs first, and if it returns false, so does this.
    /// The network at the current path position decides the mode. The vehicle is off-road when no network is found, or when the no-network command is active. A change of mode is recorded and sends event 10. Speed is updated: acceleration starts when off-road and the speed rises from zero or below to positive, and reverse applies while on a network.
    /// The tick runs in `ceil(dt / 33)` substeps of `dt / n`, each scaled by the speed tween.
    /// On a road: sounds 5 and 16 stop and the 'haze' effect stops. If the vehicle has just come from off-road, or the path position is unset, the nearest suitable path is chosen toward the steered heading's edge and set. Each substep interpolates along the path. If no destination can be chosen, the vehicle is removed and the tick returns true. Each substep takes its heading from the path segment, moves to the end point offset back by half its length, and updates the stored position and heading. A collision hit is resolved and ends the substeps. If steering exceeds the parameter threshold (or drops below its negative while on a path), the best path toward the steered edge is taken when it snaps within 4.0. With speed, a path and a lane command, the path crossed by the lane-target ray within 4.0 becomes the new path, and the stored path is cleared. Returns true.
    /// Off the road: sets the was-off-road flag and clears the path when the network differs from the stored one. Sound 5 starts when on a network and the lane flag is set. Without a network, a moving tween starts sounds 16 and 5 and the 'haze' effect, and otherwise sound 16 and 'haze' stop. Each substep runs the off-road tick, whose result is returned (true if there is none), and the collision check.
    /// Afterwards: the damage effect follows the position, and the particle receives the position, heading and velocity. During a disaster, lava height at the cell (if above zero) adds `floor(h * 3)` damage and runs the post-damage update. The speed value is the distance moved divided by `dt`.
    pub fn do_player_drive_tick_with<H: VehicleDriveHost + ?Sized>(h: &H, dt: f32) -> bool {
        let v = h.vd();
        let t = &v.base;
        let a = &t.base;
        let start = a.position.get();
        let Some(st) = h.vd_get_state() else { return false };
        let Some(p) = h.vd_drive_params() else { return false };
        let pd = PlayerDriveCell(&st);
        if (pd.with(|s| s.damage).to_f32_lossy()) > p.f[21] {
            return true;
        }
        let old_fac = pd.with(|s| s.command_press_times[1]);
        let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
        h.vd_aems(0.0 > tw, AEMS_REVERSE);
        if !h.vd_base_tick(dt) {
            return false;
        }
        let c4 = pd.with(|s| s.command_press_times[4]);
        let mut found = false;
        let pp = v.path_pos();
        let net = h.vd_get_network(&mut PlayerDriveCell(&st), &mut found, &pp, None);
        let mut off = !found;
        if c4 == KDRIVE_COMMAND_INACTIVE {
            off = net.is_none();
        }
        if u8::from(off) != pd.with(|s| s.speed_flag) {
            h.vd_send_callback(10, u32::from(off));
            pd.with(|s| s.speed_flag = u8::from(off));
        }
        let new_fac = pd.with(|s| s.command_press_times[1]);
        let accel = off && old_fac <= 0.0 && new_fac > 0.0;
        h.vd_update_speed(&mut PlayerDriveCell(&st), &p, accel, net.is_some(), dt);
        let n = drive_substeps(dt);
        let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
        let step = dt / (n.to_f32_lossy());
        let dist = step * tw;
        let mut ret = true;
        if let (Some(netr), false) = (net.as_ref(), off) {
            h.vd_aems(false, AEMS_OFF_ROAD);
            h.vd_aems(false, AEMS_SKID);
            h.vd_haze(false);
            let angle = f32::from_bits(pd.with(|s| s.value_6c));
            let heading = drive_heading(a.orientation.get(), angle);
            let mut l64 = heading;
            if h.vd_check_flag(FLAG_OFF_ROAD) || is_uninit(&v.path_pos()) {
                let pi =
                    netr.get_path_info().expect("cISC4NetworkOccupant::GetPathInfo (no null test in the original)");
                let mut edge = 0xffu8;
                let mut key = 0u32;
                h.vd_edge_from_vector(netr, &heading, &mut edge);
                let mut idx = t.path_index.get();
                let mut path = None;
                let keys =
                    pi.get_paths_near_start_point(PathInfoPathType(1), &v.path_pos(), 0xff, edge, DRIVE_PATH_RADIUS);
                if !keys.is_empty() {
                    // `choose_path_from_key_array` snaps `path_pos` itself (the path position is
                    // passed in by reference).
                    let mut q = v.path_pos();
                    path = Self::choose_path_from_key_array(&*pi, &keys, &mut q, &mut key, &mut idx);
                    v.put_path_pos(q);
                }
                if path.is_none() {
                    let keys = pi.get_paths_near_start_point(
                        PathInfoPathType(1),
                        &v.path_pos(),
                        0xff,
                        0xff,
                        DRIVE_PATH_RADIUS,
                    );
                    if !keys.is_empty() {
                        let mut q = v.path_pos();
                        path = Self::choose_path_from_key_array(&*pi, &keys, &mut q, &mut key, &mut idx);
                        v.put_path_pos(q);
                    }
                }
                h.vd_set_path(Some(netr), key, path.as_ref());
                if path.is_some() {
                    t.path_index.set(idx);
                }
            }
            h.vd_set_flag(FLAG_OFF_ROAD, false);
            // -0xa0: zeroed once before the substeps; InterpolateAlongPath writes it.
            let mut out = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let mut i = 0u32;
            while i < n {
                if !h.vd_interpolate(dist, &v.path_pos(), &mut out) && !h.vd_choose_new_destination(&l64) {
                    h.vd_remove();
                    return true;
                }
                let (p0, p1) = {
                    let path = t.path.borrow();
                    let pts = &path.as_ref().expect("+0x328 path (the original reads it unchecked)").points;
                    let k = t.path_index.get().wrap::<usize>();
                    (pts[k], pts[k + 1])
                };
                let d = Vector3 { x: p1.x - p0.x, y: p1.y - p0.y, z: p1.z - p0.z };
                l64 = drive_segment_heading(d, v.prev_orient());
                a.destination.set(out);
                let fb0 = a.rd(|s| s.radius);
                let back = [out.x - (l64.x * fb0) * 0.5, out.y - (l64.y * fb0) * 0.5, out.z - (l64.z * fb0) * 0.5];
                h.vd_move_to(&back, &v3(&l64));
                v.put_prev_orient(l64);
                v.put_path_pos(out);
                h.vd_set_flag(FLAG_MOVED, false);
                let fb0 = a.rd(|s| s.radius);
                pd.with(|s| {
                    s.position_54 = [out.x - fb0 * l64.x, out.y - fb0 * l64.y, out.z - fb0 * l64.z];
                    s.orientation_60 = v3(&l64);
                    s.orientation_48 = v3(&l64);
                });
                let mut cv = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                let mut k = 1.0f32;
                if h.vd_collision_check(&mut cv, &mut k) {
                    h.vd_resolve_collision(cv, k, &mut PlayerDriveCell(&st), &p);
                    break;
                }
                i += 1;
            }
            let has_path = t.path.borrow().is_some();
            let ang = f32::from_bits(pd.with(|s| s.value_6c));
            let m = p.f[11];
            if (has_path && -m > ang) || ang > m {
                let from = (t.rd(|s| s.path_key) >> 8).trunc::<u8>();
                let cur = t.network_occupant.borrow().clone();
                // -0x2c: the low byte of the key above, or garbage; GetEdgeFromVector always writes it.
                let mut edge = 0u8;
                h.vd_edge_from_vector(
                    cur.as_ref().expect("+0x310 (the original passes it unchecked)"),
                    &heading,
                    &mut edge,
                );
                let pi = t.path_info.borrow().clone().expect("+0x318 path info (no null test in the original)");
                let mut key = 0u32;
                let best = pi.get_best_path(PathInfoPathType(1), from, edge, &v.path_pos(), Some(&mut key), None);
                if let Some(bp) = best {
                    // R0 divergence: the original compares the tPath pointers; the port's paths are
                    // copies, so the same path is the equal value.
                    let same = t.path.borrow().as_ref() == Some(&bp);
                    if !same {
                        let mut q = v.path_pos();
                        let idx = pi.snap_point_to_path(&mut q, Some(&bp.points));
                        if (q.y - v.path_pos().y).abs() < DRIVE_SNAP_HEIGHT {
                            let cur = t.network_occupant.borrow().clone();
                            h.vd_set_path(cur.as_ref(), key, Some(&bp));
                            t.path_index.set(idx);
                            a.destination.set(q);
                        }
                    }
                }
            }
            let lane = pd.with(|s| (s.cmds.short_press[2], s.cmds.short_press[3]));
            if h.vd_actual_speed() > 0.0 && t.path.borrow().is_some() && (lane.0 != 0 || lane.1 != 0) {
                let target = drive_lane_target(a.orientation.get(), lane.0 != 0);
                let pi = t.path_info.borrow().clone().expect("+0x318 path info (no null test in the original)");
                let mut hit = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                let mut key = 0u32;
                // The path index is taken from the path when one was picked above; otherwise it is
                // garbage that the call overwrites.
                let mut idx = t.path_index.get();
                if pi.get_path_intersection(
                    t.rd(|s| s.path_key),
                    &a.position.get(),
                    &target,
                    DRIVE_LANE_TOLERANCE,
                    &mut hit,
                    &mut key,
                    &mut idx,
                ) {
                    let path = pi.get_path_by_key(key, None);
                    pi.snap_point_to_path(&mut hit, path.as_ref().map(|q| &q.points[..]));
                    if (hit.y - a.position.get().y).abs() < DRIVE_SNAP_HEIGHT {
                        h.vd_set_path(Some(netr), key, None);
                        t.path_index.set(idx);
                    }
                }
            }
        } else {
            h.vd_set_flag(FLAG_OFF_ROAD, true);
            let cur = t.network_occupant.borrow().clone();
            if !same_occupant(net.as_ref(), cur.as_ref()) {
                h.vd_set_path(net.as_ref(), 0, None);
            }
            let on = t.network_occupant.borrow().is_some();
            if on && pd.with(|s| s.speed_flag) != 0 {
                h.vd_aems(true, AEMS_OFF_ROAD);
            }
            let on = t.network_occupant.borrow().is_some();
            if on || crate::automata::tween_value(a.rd(|s| s.speed_tween)) == 0.0 {
                h.vd_aems(false, AEMS_SKID);
                h.vd_haze(false);
            } else {
                h.vd_aems(true, AEMS_SKID);
                h.vd_aems(true, AEMS_OFF_ROAD);
                h.vd_haze(true);
            }
            let mut i = 0u32;
            while i < n {
                ret = h.vd_off_road_tick(step, &st, dist, &p, net.as_ref());
                let mut cv = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                let mut k = 1.0f32;
                if h.vd_collision_check(&mut cv, &mut k) {
                    h.vd_resolve_collision(cv, k, &mut PlayerDriveCell(&st), &p);
                    break;
                }
                i += 1;
            }
        }
        let pos = a.position.get();
        if let Some(fx) = pd.with(|s| s.damage_effect.clone()) {
            fx.set_source_transform(&transform_at(1, 1, [pos.x, pos.y, pos.z]));
        }
        if let Some(part) = pd.with(|s| s.particle.clone()) {
            let obj = part.borrow().object;
            if !obj.is_null() {
                let o = a.orientation.get();
                // SAFETY: the particle's rigid body lives in the particle system's simulator while
                // the particle is in its list, as in the original (no other reference is live).
                let b = unsafe { &mut *obj };
                b.pos = [pos.x, pos.z];
                b.angle = -framework::x86_libm::atan2f(o.x, o.z);
                b.z = pos.y + b.half_height;
                b.vel = [(o.x * DRIVE_PARTICLE_SPEED) * tw, (DRIVE_PARTICLE_SPEED * o.z) * tw];
            }
        }
        let dl = ctx().disaster_layer();
        if dl.is_a_disaster_ongoing()
            && let Some(m) = dl.get_disaster_manager(VOLCANO_MANAGER_ID)
            && let Some(vol) = m.as_volcano_manager()
        {
            let cx = drive_floor(pos.x * 0.0625);
            let cz = drive_floor(0.0625 * pos.z);
            let lava = vol.get_lava_height_by_city_cell(cx, cz);
            if lava > 0.0 {
                let add = drive_floor(lava * DRIVE_LAVA_DAMAGE);
                pd.with(|s| s.damage = s.damage.wrapping_add(add.cast_unsigned()));
                h.vd_update_after_damage(&mut PlayerDriveCell(&st), &p);
            }
        }
        let end = a.position.get();
        let (dx, dy, dz) = (end.x - start.x, end.y - start.y, end.z - start.z);
        a.put_actual_speed(((dx * dx + dy * dy) + dz * dz).sqrt() / dt);
        ret
    }

    /// Off-road step of the player-drive tick; see [`do_player_drive_off_road_tick_with`].
    pub fn do_player_drive_off_road_tick(
        this: &dyn VehicleClass,
        step: f32,
        s: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        p: &AutomataPlayerDriveParams,
        net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        Self::do_player_drive_off_road_tick_with(this, step, s, dist, p, net)
    }

    /// The speed argument and the network are not used. Distance zero returns true. An unset path position starts at the position plus half the length along the orientation.
    /// The front point moves `dist` along the steered heading. The new direction runs from the back point, moved along its heading, to the front point, normalized; if too short, the orientation is used. The back point moves `dist` that way and takes the network's altitude.
    /// If the front point (back plus direction times length) lies in a lot, the path position becomes the hit point at the back point's height. The direction slides along the lot edge (`u - n * 1.1 * (u · n)` in x and z), kept only if at least 0.9 long, scaled by the tween and that length, otherwise it stops at zero. The speed is zeroed and the tween is set toward zero speed. The direction and back point are placed behind the path position.
    /// Otherwise the path position is the front point at the back point's height. The direction runs from the back point to it (or the orientation if too short), the back point moves behind it, and the heading turns toward it by the turn-rate parameter.
    /// Then the vehicle moves to the midpoint of the back point and path position, with the direction. Returns true.
    pub fn do_player_drive_off_road_tick_with<H: VehicleDriveHost + ?Sized>(
        h: &H,
        _step: f32,
        st: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        p: &AutomataPlayerDriveParams,
        _net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        if dist == 0.0 {
            return true;
        }
        let v = h.vd();
        let a = &v.base.base;
        let pd = PlayerDriveCell(st);
        let o = a.orientation.get();
        let hd = drive_heading(o, f32::from_bits(pd.with(|s| s.value_6c)));
        if is_uninit(&v.path_pos()) {
            let fb0 = a.rd(|s| s.radius);
            let pos = a.position.get();
            v.put_path_pos(Vector3 {
                x: pos.x + (fb0 * o.x) * 0.5,
                y: pos.y + (fb0 * o.y) * 0.5,
                z: (fb0 * o.z) * 0.5 + pos.z,
            });
        }
        let pp = v.path_pos();
        let target = Vector3 { x: hd.x * dist + pp.x, y: pp.y + hd.y * dist, z: hd.z * dist + pp.z };
        let (b, f60) = pd.with(|s| (arr3(s.position_54), arr3(s.orientation_60)));
        let d = Vector3 {
            x: target.x - (f60.x * dist + b.x),
            y: target.y - (f60.y * dist + b.y),
            z: target.z - (f60.z * dist + b.z),
        };
        let len = ((d.x * d.x + d.y * d.y) + d.z * d.z).sqrt();
        let dir = if len > KF_AUTOMATON_ORIENTATION_EPSILON {
            let inv = 1.0f32 / len;
            Vector3 { x: d.x * inv, y: d.y * inv, z: d.z * inv }
        } else {
            o
        };
        pd.with(|s| s.position_54 = [b.x + dir.x * dist, b.y + dir.y * dist, b.z + dir.z * dist]);
        // The drive network lookup reads the point first and writes the result last, so a copy in
        // and out is the same.
        let back = arr3(pd.with(|s| s.position_54));
        let mut found = false;
        let mut q = back;
        h.vd_get_network(&mut PlayerDriveCell(st), &mut found, &back, Some(&mut q));
        pd.with(|s| s.position_54 = v3(&q));
        let fb0 = a.rd(|s| s.radius);
        let b = q;
        let front = Vector3 { x: fb0 * dir.x + b.x, y: fb0 * dir.y + b.y, z: fb0 * dir.z + b.z };
        let mut hit = [0f32; 2];
        let mut nrm = [0f32; 2];

        let moved = if h.vd_lot_intersection(&v.path_pos(), &front, &mut hit, &mut nrm) {
            let at = Vector3 { x: hit[0], y: pd.with(|s| s.position_54[1]), z: hit[1] };
            v.put_path_pos(at);
            let mut found = false;
            let mut q = at;
            h.vd_get_network(&mut PlayerDriveCell(st), &mut found, &at, Some(&mut q));
            v.put_path_pos(q);
            let inv = 1.0f32 / (dir.z * dir.z + dir.x * dir.x).sqrt();
            let (ux, uz) = (inv * dir.x, inv * dir.z);
            let dot = nrm[1] * uz + nrm[0] * ux;
            let rx = ux - dot * (DRIVE_SLIDE_REFLECT * nrm[0]);
            let rz = uz - dot * (DRIVE_SLIDE_REFLECT * nrm[1]);
            let rl = (rx * rx + rz * rz).sqrt();
            let (speed, nd) = if DRIVE_SLIDE_MIN > rl {
                (0.0f32, dir)
            } else {
                let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
                let inv = 1.0f32 / rl;
                (tw * rl, Vector3 { x: inv * rx, y: 0.0, z: rz * inv })
            };
            pd.with(|s| s.speed_38 = 0.0);
            let mut tt = a.rd(|s| s.speed_tween);
            tween_set_desired(&mut tt, speed, 0.0);
            a.put_speed_tween(tt);
            let fb0 = a.rd(|s| s.radius);
            let pp = v.path_pos();
            pd.with(|s| {
                s.speed = speed;
                s.orientation_60 = v3(&nd);
                s.position_54 = [pp.x - nd.x * fb0, pp.y - nd.y * fb0, pp.z - nd.z * fb0];
            });
            nd
        } else {
            let fb0 = a.rd(|s| s.radius);
            let mut at = Vector3 { x: dir.x * fb0 + b.x, y: dir.y * fb0 + b.y, z: dir.z * fb0 + b.z };
            at.y = b.y;
            v.put_path_pos(at);
            let mut found = false;
            let mut q = at;
            h.vd_get_network(&mut PlayerDriveCell(st), &mut found, &at, Some(&mut q));
            v.put_path_pos(q);
            let pp = q;
            let d2 = Vector3 { x: pp.x - b.x, y: pp.y - b.y, z: pp.z - b.z };
            let len = ((d2.x * d2.x + d2.y * d2.y) + d2.z * d2.z).sqrt();
            let nd = if len > KF_AUTOMATON_ORIENTATION_EPSILON {
                let inv = 1.0f32 / len;
                Vector3 { x: d2.x * inv, y: d2.y * inv, z: d2.z * inv }
            } else {
                a.orientation.get()
            };
            let fb0 = a.rd(|s| s.radius);
            let k = p.f[12];
            pd.with(|s| {
                s.position_54 = [pp.x - fb0 * nd.x, pp.y - fb0 * nd.y, pp.z - fb0 * nd.z];
                let h0 = s.orientation_60;
                s.orientation_60 = [(nd.x - h0[0]) * k + h0[0], (nd.y - h0[1]) * k + h0[1], (nd.z - h0[2]) * k + h0[2]];
            });
            nd
        };
        let b = arr3(pd.with(|s| s.position_54));
        let pp = v.path_pos();
        let mid = [pp.x - (pp.x - b.x) * 0.5, pp.y - (pp.y - b.y) * 0.5, pp.z - (pp.z - b.z) * 0.5];
        h.vd_move_to(&mid, &v3(&moved));
        true
    }

    /// Collision check for the vehicle; see [`do_collision_check_with`].
    pub fn do_collision_check(this: &dyn VehicleClass, out: &mut Vector3, k: &mut f32) -> bool {
        Self::do_collision_check_with(this, out, k)
    }

    /// The velocity is the orientation scaled to the tween's value; at zero length the orientation is used as is.
    /// Candidates are vehicles of the matching type IDs whose bounding box, grown by 24, overlaps. If there are none, the list is cleared and it returns false. The occupant list is released when there are none.
    /// Each other candidate must overlap this vehicle's box by more than 1.0 in x or z, be an automaton without flag 1, be accepted by `ShouldCollide`, and have an oriented box that hits this one. Its relative velocity (its orientation scaled to its speed, minus this vehicle's) and mass ratio (its box area over this one's) are reported through `out` and `k` when the ratio is 2.0 or more or the relative speed beats the best so far.
    /// A ratio under 2.0 means the other vehicle handles a collision with this one at the middle of the overlap. In state 16, sound 7 restarts. The hit count grows.
    /// Finally the occupant list is released, and the function returns whether the hit count (kept as a byte) is nonzero.
    pub fn do_collision_check_with<H: VehicleDriveHost + ?Sized>(h: &H, out: &mut Vector3, k: &mut f32) -> bool {
        let a = &h.vd().base.base;
        let o = a.orientation.get();
        let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
        let l2 = (o.x * o.x + o.y * o.y) + o.z * o.z;
        let vel = if l2 > 0.0 {
            let s = tw / l2.sqrt();
            Vector3 { x: o.x * s, y: s * o.y, z: s * o.z }
        } else {
            o
        };
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        h.vd_bounding_box(&mut lo, &mut hi);
        let mut qlo = [0f32; 3];
        let mut qhi = [0f32; 3];
        for i in 0..3 {
            qlo[i] = lo[i] + -COLLISION_MARGIN;
            qhi[i] = hi[i] + COLLISION_MARGIN;
        }
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !h.vd_occupants_in_box(&mut list, &qlo, &qhi) {
            return false;
        }
        if list.is_empty() {
            h.vd_release_occupant_list(&mut list);
            return false;
        }
        let me = h.vd_obb(None);
        let mass = (me.half_extent_x * 4.0) * me.half_extent_z;
        let mut best = f32::from_bits(0xff7f_ffff);
        let mut count = 0u8;
        let others = list.clone();
        for occ in &others {
            if h.vd_is_self(occ) {
                continue;
            }
            // The original reads the other box into the query box's buffers (no longer used).
            let mut olo = [0f32; 3];
            let mut ohi = [0f32; 3];
            occ.get_bounding_box(&mut olo, &mut ohi);
            let mut imin = [0f32; 3];
            let mut imax = [0f32; 3];
            if !::av_lib::geometry_utilities::GeometryUtilities::bounding_boxes_intersect(
                &lo,
                &hi,
                &olo,
                &ohi,
                Some(&mut imin),
                Some(&mut imax),
            ) {
                continue;
            }
            if !((imax[0] - imin[0]).abs() > 1.0) && !((imax[2] - imin[2]).abs() > 1.0) {
                continue;
            }
            let Some(other) = occ.as_automaton() else { continue };
            if other.check_automata_flag(1) {
                continue;
            }
            let ob = h.vd_obb(Some(&other));
            if !h.vd_should_collide(&other) || !me.test_for_collision(&ob) {
                continue;
            }
            let mut ov = [0f32; 3];
            other.get_orientation(&mut ov);
            let sp = other.get_actual_speed();
            let mass_b = (ob.half_extent_x * 4.0) * ob.half_extent_z;
            let l2 = (ov[0] * ov[0] + ov[1] * ov[1]) + ov[2] * ov[2];
            if l2 > 0.0 {
                let s = sp / l2.sqrt();
                ov = [ov[0] * s, s * ov[1], s * ov[2]];
            }
            let rel = Vector3 { x: ov[0] - vel.x, y: ov[1] - vel.y, z: ov[2] - vel.z };
            let rlen = ((rel.x * rel.x + rel.y * rel.y) + rel.z * rel.z).sqrt();
            let ratio = mass_b / mass;
            if ratio >= COLLISION_HEAVY || rlen > best {
                *out = rel;
                *k = ratio;
                best = rlen;
            }
            if COLLISION_HEAVY > ratio {
                let c = Vector3 {
                    x: (imax[0] - imin[0]) * 0.5 + imin[0],
                    y: (imax[1] - imin[1]) * 0.5 + imin[1],
                    z: (imax[2] - imin[2]) * 0.5 + imin[2],
                };
                other.handle_collision(h.vd_me().as_ref(), &c);
            }
            if h.vd_find_state(16) {
                h.vd_aems(false, AEMS_CRASH);
                h.vd_aems(true, AEMS_CRASH);
            }
            count = count.wrapping_add(1);
        }
        h.vd_release_occupant_list(&mut list);
        count != 0
    }
}

#[cfg(test)]
mod tests_player_drive;

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::automata::Automaton;
    use crate::traffic_automata::TrafficAutomaton;
    use av_iface::PersistResourceKey;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<VehicleState>();
    };

    fn fresh() -> Vehicle {
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        Vehicle::new(TrafficAutomaton::new(Automaton::new(None, key)))
    }

    #[test]
    fn default_state_matches_constructor() {
        let v = fresh();
        let u = uninit_vector();
        assert_eq!(v.headlight_fade_timer(), 0.0);
        assert_eq!(v.trailer_distance(), 0.0);
        assert_eq!(v.motion_blur_slot(), 0);
        assert_eq!(v.path_pos(), u);
        assert_eq!(v.prev_orient(), u);
        assert_eq!(*v.st.borrow(), VehicleState::default());
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let v = fresh();
        v.put_trailer_distance(1.5);
        // The argument reads the state while the setter runs: the borrows must not overlap.
        v.put_trailer_distance(v.trailer_distance() + 2.0);
        assert_eq!(v.trailer_distance(), 3.5);
        let p = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        v.put_path_pos(p);
        v.put_prev_orient(v.path_pos());
        assert_eq!(v.prev_orient(), p);
        v.put_motion_blur_slot(v.motion_blur_slot().wrapping_add(1) & 3);
        assert_eq!(v.motion_blur_slot(), 1);
        v.put_headlight_fade_timer(-0.25);
        assert_eq!(v.headlight_fade_timer(), -0.25);
    }
}

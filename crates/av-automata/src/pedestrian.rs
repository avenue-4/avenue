//! Pedestrians and the first part of the pedestrian manager. The rest of the manager is implemented separately.
//! Layout: the traffic automaton base occupies the first part of the struct. The crowd reaction (1 or 2) is in `crowd_reaction`, the pushed flag in `pushed`, the push vector in `push_vector`, the collision timer in
//! `collision_timer` and the animation rate in `anim_frame_rate`.
//! Float arithmetic is f32, in the operation order of the machine code. Where the original listing and the machine code disagree, the machine code is followed (noted at each function).

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, TargetRef};
use framework::string::EngineString;

use crate::automata::{
    AutomataManager, AutomataStateRiotLeader, Automaton, AutomatonClass, tween_set_desired, with_s_random,
    with_tuning_params,
};
use crate::traffic_automata::{
    LayerUpdate, TrafficAutomataManager, TrafficAutomataManagerOps, TrafficAutomaton, TrafficAutomatonClass,
    TrafficManagerVirtuals,
};

/// The class ID returned by `get_gz_clsid`, and the interface ID for which interface answers with `this`.
pub const CLSID_PEDESTRIAN: u32 = 0x896e_75af;
/// Size of the pedestrian object in bytes, which is also the allocation block size.
pub const SIZEOF_PEDESTRIAN: usize = 0x3b8;
/// The occupant type the constructor stores (1231968131), the one
/// `TestCollisionExpensive` asks the occupant manager for.
pub const PEDESTRIAN_OCCUPANT_TYPE: u32 = 0x496e_5783;
/// The crowd reaction message the manager listens to (Init/Shutdown/DoMessage, `0xa9e3b6e2`).
pub const MSG_CROWD_REACTION: u32 = <msg::CrowdReaction as MessageId>::ID;
/// The answer `HandleCrowdReactionEvent` sends (`-1444694301`).
pub const MSG_CROWD_REACTION_RESULT: u32 = <msg::CrowdReactionResult as MessageId>::ID;
/// The message that the pedestrian's message handler reads and discards.
pub const MSG_PEDESTRIAN_IGNORED: u32 = <msg::Cheat as MessageId>::ID;
/// OccupantInterface (the interface lookup of `DoMessage`, 0x26bb767e): in the port the message's object
/// already travels as `Rc<dyn OccupantInterface>`.
pub const IID_OCCUPANT_QI: u32 = 0x26bb_767e;
/// The disaster id `DoIgniteTick` asks the disaster layer for (1646058035).
const DISASTER_FIRE_ID: u32 = 0x621c_da33;
/// The flags `ConstrainVectorToNetworkTile` gets from the pedestrian (3145).
const CONSTRAIN_FLAGS: u32 = 0xc49;

/// X step for each riot leader direction.
pub const RIOT_DIR_X: [i32; 4] = [1, 0, -1, 0];
/// Z step for each riot leader direction.
pub const RIOT_DIR_Z: [i32; 4] = [0, 1, 0, -1];
/// Order in which the riot leader tries directions, relative to its heading.
pub const RIOT_TRY_DIR: [i32; 4] = [0, 1, 3, 2];
/// Tolerance used when comparing orientations in the traffic automaton base.
pub const ORIENTATION_EPSILON: f32 = 1e-5;

use framework::cast::*;
use framework::x86::cvttss2si;

fn arr(v: &Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: &[f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

fn same_ptr<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The state id of a tAutomataState.
fn state_id(s: &RefCell<tAutomataState>) -> u32 {
    s.borrow().base().qword_8.trunc::<u32>()
}

/// The controller of a tAutomataState.
fn state_controller(s: &Rc<RefCell<tAutomataState>>) -> Option<Rc<dyn AutomataControllerInterface>> {
    s.borrow().base().controller.clone()
}

/// The message server (`SL::spMS2` is `dyn Any` in the av_iface), as `automata_controller.rs`.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

// ---- functions of other fichas, called with the signature they will have ----

/// Shutdown for the traffic automaton base is implemented in `traffic_automata.rs`.
fn traffic_shutdown(this: &dyn TrafficAutomatonClass) -> bool {
    TrafficAutomaton::shutdown(this)
}
/// Clears `*ppv`. Interface ID 0x8b99ee7c gives this object at offset zero, with `AddRef`, as the `Rc<dyn TrafficAutomatonClass>` that `city_situation_manager.rs` requests. Any other interface ID is passed to the automaton base's interface lookup, called directly.
/// The pedestrian passes itself: the `Rc` of `this` comes from `me_pedestrian`.
fn traffic_query_face(this: &dyn PedestrianClass, iid: u32) -> Option<framework::DynObj> {
    if crate::traffic_automata::traffic_automaton_qi_is_this(iid) {
        return this.me_pedestrian().map(|p| framework::answer!(dyn TrafficAutomatonClass, p));
    }
    Automaton::query_face(this.as_class(), iid)
}
/// Serialises the traffic automaton base state. Implemented in `traffic_automata.rs`.
fn traffic_write(this: &dyn TrafficAutomatonClass, os: &dyn OStream) -> bool {
    TrafficAutomaton::write(this, os)
}
/// Reads the traffic automaton base state. Implemented in `traffic_automata.rs`.
fn traffic_read(this: &dyn TrafficAutomatonClass, is: &dyn IStream) -> bool {
    TrafficAutomaton::read(this, is)
}
/// Snaps to the path via the traffic automaton base and returns its bool result. `DoStrikeTick` tests this result. The trait method of the same name returns nothing.
fn traffic_snap_to_path(this: &dyn TrafficAutomatonClass) -> bool {
    this.snap_to_path_bool()
}
/// The network occupant stored in a traffic network map tile info (its first field). `TileInfo` is `dyn Any` in av_iface, and `traffic_automata.rs` reads it through the cast installed by `set_traffic_tile_info_cast`.
fn tile_info_occupant(info: &Rc<TrafficNetworkMap_TileInfo>) -> Option<Rc<dyn NetworkOccupantInterface>> {
    crate::traffic_automata::tile_info_occupant(info)
}
/// The crowd state's stored behaviour template (the `PushState` field, `base.f30` in automata.rs) holds a vector of animation names. The count is the byte span divided by 40, and element i is 40 bytes after element i-1. The caller checks the field for null first.
fn crowd_state_anim_names(s: &Rc<RefCell<tAutomataState>>) -> Vec<EngineString> {
    let p = s.borrow().base().cleared_30;
    // SAFETY: the pointer is the tBehaviorTemplate that PushState stored; the templates live in the
    // script system for the whole city (as automata.rs/traffic_automata.rs read it).
    let t = unsafe { &*(p as *const tBehaviorTemplate) };
    t.names.iter().map(|n| EngineString::from_str(n)).collect()
}
thread_local! {
    /// The pedestrian managers this crate created, kept typed next to the interface the city publishes.
    static PEDESTRIAN_MANAGERS: av_iface::concrete_slot::ConcreteSlot<PedestrianManager> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

/// The pedestrian manager behind an automata-manager interface, or None when the manager is not a
/// pedestrian manager this crate created.
pub(crate) fn pedestrian_manager_behind(m: &Rc<dyn AutomataManagerInterface>) -> Option<Rc<PedestrianManager>> {
    PEDESTRIAN_MANAGERS.with(|s| s.get(m))
}

/// The city's automata manager is handed out as a generic `AutomataManagerInterface`, but the traffic trait needs the traffic manager type. The pedestrian manager sits at offset zero of both, so the cast is a plain reinterpretation.
/// The conversion requests `CLSID_SC4_PEDESTRIAN_MANAGER`, which answers with the same object (as in watercraft.rs). Whoever assembles the manager must answer it with the `Rc<PedestrianManager>`.
fn as_traffic_manager(m: &Rc<dyn AutomataManagerInterface>) -> Rc<dyn TrafficAutomataManagerOps> {
    pedestrian_manager_behind(m)
        .expect("SL::spCity->GetPedestrianManager() is a cSC4PedestrianManager (the original casts unchecked)")
}

// ---------------------------------------------------------------------------------------------
// Pedestrian
// ---------------------------------------------------------------------------------------------

/// Plain-data state of [`Pedestrian`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PedestrianState {
    /// The crowd reaction: 2 for event data 0, else 1 (serialized as Uint32).
    pub crowd_reaction: i32,
    /// Set by another pedestrian's `TestCollisionExpensive` (push pending).
    pub pushed: u8,
    /// The push vector that comes with `pushed`.
    pub push_vector: Vector3,
    /// The collision timer (ms) of `TestCollisionExpensive`.
    pub collision_timer: f32,
    /// The animation frame rate (`UpdateAnimation`).
    pub anim_frame_rate: f32,
}

impl Default for PedestrianState {
    fn default() -> Self {
        PedestrianState {
            crowd_reaction: 0,
            pushed: 0,
            push_vector: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
            collision_timer: 0.0,
            anim_frame_rate: f32::from_bits(0x3c23_d70a),
        }
    }
}

plain_state_accessors!(Pedestrian, st, {
    crowd_reaction / put_crowd_reaction: i32,
    pushed / put_pushed: u8,
    push_vector / put_push_vector: Vector3,
    collision_timer / put_collision_timer: f32,
    anim_frame_rate / put_anim_frame_rate: f32,
});

/// The pedestrian object, 0x3b8 bytes.
pub struct Pedestrian {
    /// The traffic automaton base.
    pub base: TrafficAutomaton,
    /// The plain-data members (crowd reaction, push state, collision timer, animation rate).
    pub(crate) st: RefCell<PedestrianState>,
}

/// The virtual methods the pedestrian adds on top of the traffic automaton base, plus the object glue.
pub trait PedestrianClass: TrafficAutomatonClass {
    /// The embedded class.
    fn pedestrian(&self) -> &Pedestrian;
    /// The object as this trait.
    fn as_pedestrian_class(&self) -> &dyn PedestrianClass;
    /// This pedestrian as the `Rc` the interface lookup hands out (`me.upgrade()`).
    fn me_pedestrian(&self) -> Option<Rc<dyn PedestrianClass>>;
    /// Handles the pedestrian coming to a stop.
    fn handle_stopped(&self) -> bool {
        Pedestrian::handle_stopped(self.as_pedestrian_class())
    }
    /// Recalculates the pedestrian's path offset.
    fn recalculate_path_offset(&self) {
        self.pedestrian().recalculate_path_offset();
    }
    /// Handles the removal of the pedestrian's network occupant.
    fn handle_network_occupant_removed(&self) {
        Pedestrian::handle_network_occupant_removed(self.as_pedestrian_class());
    }
}

/// The members and virtual methods that the collision test, forward movement and the bee-line tick read or call on the pedestrian.
/// `PedMotionOf` is the real object. The test suite for this seam (`tests_motion`) implements the trait with fakes.
pub trait PedestrianMotion {
    /// The `pushed` flag.
    fn pushed(&self) -> u8;
    /// Stores the `pushed` flag.
    fn put_pushed(&self, v: u8);
    /// The push vector.
    fn push_vec(&self) -> Vector3;
    /// Stores the push vector.
    fn put_push_vec(&self, v: Vector3);
    /// The `collision_timer`.
    fn collide_timer(&self) -> f32;
    /// Stores the `collision_timer`.
    fn put_collide_timer(&self, v: f32);
    /// The position.
    fn position(&self) -> Vector3;
    /// The direction (`DoBeeLineTick`).
    fn direction(&self) -> Vector3;
    /// Returns this pedestrian as an occupant (`self_occupant`).
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    /// Returns the current speed (`current_speed`).
    fn current_speed(&self) -> f32;
    /// Returns the speed modifier (`speed_modifier`).
    fn speed_modifier(&self) -> f32;
    /// Checks whether an automata flag is set (`check_flag`).
    fn check_flag(&self, automata_flag: u32) -> bool;
    /// Moves to the given position and direction (`move_to_pos`).
    fn move_to_pos(&self, pos: &[f32; 3], dir: &[f32; 3]);
    /// Updates the attraction (`update_attraction_slot`).
    fn update_attraction_slot(&self);
    /// `TestCollisionExpensive`'s write into another occupant: a flag set to 1 and a push vector
    /// written through the occupant pointer (`pushed` and `push_vector` of the pedestrian), with no
    /// class check.
    fn push_other(&self, o: &Rc<dyn OccupantInterface>, push: Vector3);
}

/// The real pedestrian as `PedestrianMotion`.
pub struct PedMotionOf<'a>(pub &'a dyn PedestrianClass);

impl PedestrianMotion for PedMotionOf<'_> {
    fn pushed(&self) -> u8 {
        self.0.pedestrian().pushed()
    }
    fn put_pushed(&self, v: u8) {
        self.0.pedestrian().put_pushed(v);
    }
    fn push_vec(&self) -> Vector3 {
        self.0.pedestrian().push_vector()
    }
    fn put_push_vec(&self, v: Vector3) {
        self.0.pedestrian().put_push_vector(v);
    }
    fn collide_timer(&self) -> f32 {
        self.0.pedestrian().collision_timer()
    }
    fn put_collide_timer(&self, v: f32) {
        self.0.pedestrian().put_collision_timer(v);
    }
    fn position(&self) -> Vector3 {
        self.0.automaton().position.get()
    }
    fn direction(&self) -> Vector3 {
        self.0.automaton().rd(|s| s.attraction_vector)
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.0.as_occupant()
    }
    fn current_speed(&self) -> f32 {
        self.0.get_current_speed()
    }
    fn speed_modifier(&self) -> f32 {
        self.0.get_speed_modifier()
    }
    fn check_flag(&self, automata_flag: u32) -> bool {
        self.0.check_automata_flag(automata_flag)
    }
    fn move_to_pos(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.0.move_to(Some(pos), Some(dir));
    }
    fn update_attraction_slot(&self) {
        self.0.update_attraction();
    }
    /// Only pedestrians carry occupant type 0x496e5783, so the occupant answers
    /// `CLSID_SC4_PEDESTRIAN`; the original writes without checking (same result).
    fn push_other(&self, o: &Rc<dyn OccupantInterface>, push: Vector3) {
        if let Some(other) = crate::automata::automaton_class_of(o).and_then(|c| c.as_pedestrian()) {
            let op = other.pedestrian();
            op.put_pushed(1);
            op.put_push_vector(push);
        }
    }
}

impl Pedestrian {
    fn automaton(&self) -> &Automaton {
        &self.base.base
    }

    // ---- triviais ----

    /// Blocks of 952 (0x3b8) bytes come from a dedicated pool (malloc/free). Other sizes use the global allocator.
    /// Rust owns the memory through `Rc`, so the pool is not reproduced. This only answers whether the pool would serve `size`.
    pub fn uses_pedestrian_allocator(size: usize) -> bool {
        size == SIZEOF_PEDESTRIAN
    }

    /// Shutdown is the traffic automaton base's shutdown.
    pub fn shutdown(this: &dyn PedestrianClass) -> bool {
        traffic_shutdown(this.as_traffic_class())
    }

    /// Slowing down for stop lights does nothing, because pedestrians ignore lights.
    pub fn slow_down_for_stop_light(&self) {}

    /// The pedestrian's class ID (0x896e75af) gives this object, with `AddRef`. Any other interface ID is passed to the traffic automaton base's interface lookup.
    pub fn query_face(this: &dyn PedestrianClass, iid: u32) -> Option<framework::DynObj> {
        if iid == CLSID_PEDESTRIAN {
            return this.me_pedestrian().map(|o| framework::answer!(dyn PedestrianClass, o));
        }
        traffic_query_face(this, iid)
    }

    /// Radius of a pedestrian: 0.5.
    pub fn get_radius(&self) -> f32 {
        0.5
    }

    /// Class ID of the pedestrian: 0x896e75af.
    pub fn get_gz_clsid(&self) -> u32 {
        CLSID_PEDESTRIAN
    }

    /// The destructor has no logic of its own. The value is dropped implicitly.
    pub fn drop_note() {}

    // ---- construction ----

    /// Builds a pedestrian around its traffic automaton base, which is constructed first from the manager and the persist key.
    /// The crowd reaction, the pushed flag, the push vector and the collision timer start at zero. The animation rate is 0.01 and the occupant type is 0x496e5783.
    /// The default speed is a random value from `RandomSint32RangeUniform` over the tuning range, times 1/3600, drawn from the automaton's random generator. It is set as the desired speed in the tween with a value of 0.0.
    /// The speed factor is the f32 constant 0x3991a2b5. An earlier constant, 0x39b60b61 (1/2880), was caught by a test with range 1..1.
    pub fn new(base: TrafficAutomaton) -> Self {
        let p = Self { base, st: RefCell::new(PedestrianState::default()) };
        p.automaton().occ.set_type(PEDESTRIAN_OCCUPANT_TYPE);
        let (lo, hi) = with_tuning_params(|t| (t.int_params[6].cast_signed(), t.int_params[7].cast_signed()));
        let r = with_s_random(|r| r.random_sint32_range_uniform(lo, hi));
        let speed = r.to_f32_lossy() * f32::from_bits(0x3991_a2b5);
        p.automaton().put_default_speed(speed);
        p.set_desired_speed_tween(speed);
        p
    }

    /// Sets the speed tween's desired value to v, with 0.0 (`tween_set_desired`).
    fn set_desired_speed_tween(&self, v: f32) {
        let mut t = self.automaton().rd(|s| s.speed_tween);
        tween_set_desired(&mut t, v, 0.0);
        self.automaton().put_speed_tween(t);
    }

    /// Initialises the pedestrian. If the occupant is not yet initialised (`IsInitialized`), the path offset is recalculated first. Then the base's `init` runs.
    pub fn init(this: &dyn PedestrianClass) -> bool {
        let occ = this.as_occupant().expect("cSC4Pedestrian+0x8 (cSC4Occupant)");
        if !occ.is_initialized() {
            this.pedestrian().recalculate_path_offset();
        }
        TrafficAutomaton::init(this.as_traffic_class())
    }

    /// Moves to a position with a direction. The direction is passed to the automaton base's `MoveTo` with its y component zeroed, so pedestrians stay upright.
    pub fn move_to(this: &dyn PedestrianClass, pos: Option<&[f32; 3]>, dir: Option<&[f32; 3]>) -> bool {
        match dir {
            Some(d) => {
                let flat = [d[0], 0.0, d[2]];
                this.automaton().move_to(this.as_class(), pos, Some(&flat))
            }
            None => this.automaton().move_to(this.as_class(), pos, None),
        }
    }

    /// Animation tick. The stopped flag (32) is checked before and after the base tick.
    /// When the pedestrian controls itself: if it has just stopped, it calls `HandleStopped`. Otherwise, if it was stopped before, it plays animation 0.
    /// Returns the base's result.
    pub fn do_animation_tick(this: &dyn PedestrianClass, ticks: u32, dt: f32) -> bool {
        let was = this.check_automata_flag(32);
        let r = TrafficAutomaton::do_animation_tick(this.as_traffic_class(), ticks, dt);
        if !AutomatonClass::get_self_controlling(this) {
            return r;
        }
        let now = this.check_automata_flag(32);
        if now && !was {
            this.handle_stopped();
            return r;
        }
        if !was {
            return r;
        }
        this.play_anim_by_id(0);
        r
    }

    /// After the base's choice, if there is a controller and a network occupant and the absolute value of the field at 0xdc is at least 20, the direction at 0xe0 is normalised in place. Its edge is taken from the vector with `get_edge_from_vector`, which returns true.
    /// If that edge is not the low byte of the path key, the path info's best path is requested with arguments 2, 255, the edge and the position. If a path comes back, a trip is started on the network occupant with the key and `true`, and that is the result.
    pub fn choose_new_destination(this: &dyn PedestrianClass) -> bool {
        if !TrafficAutomaton::choose_new_destination(this.as_traffic_class()) {
            return false;
        }
        let a = this.automaton();
        let occ = this.traffic().network_occupant.borrow().clone();
        let occ = match occ {
            Some(o) if a.controller.borrow().is_some() => o,
            _ => return true,
        };
        if !(a.rd(|s| s.attraction_max_speed).abs() >= 20.0) {
            return true;
        }
        let d = a.rd(|s| s.attraction_vector);
        let len = (d.z * d.z + (d.x * d.x + d.y * d.y)).sqrt();
        let inv = 1.0f32 / len;
        let n = Vector3 { x: d.x * inv, y: d.y * inv, z: inv * d.z };
        a.put_attraction_vector(n);
        let mut edge = 0u8;
        this.get_edge_from_vector(&occ, &n, &mut edge, true);
        if edge == this.get_path_key().trunc::<u8>() {
            return true;
        }
        let Some(pi) = occ.get_path_info() else { return true };
        let mut key = 0u32;
        let pos = a.position.get();
        if pi.get_best_path(PathInfoPathType(2), 255, edge, &pos, Some(&mut key), None).is_none() {
            return true;
        }
        this.start_trip(Some(&occ), key, true)
    }

    /// The collision timer accumulates `dt`. Below 500, nothing happens.
    /// Otherwise the timer restarts and the occupants of the pedestrian occupant type within the box from `p - (1, 0, 1)` to `p + (1, 2, 1)` are listed. The first occupant other than this pedestrian that is closer than 1.0 to `p` is pushed: the pushed flag is set to 1 and the push vector becomes its offset from `p`. If it is closer than 0.01, the push vector gets two random values in [-0.5, 0.5] for x and z, with y = 0. The search then stops and the list is released.
    /// Returns true when someone was pushed.
    /// Pushing writes state onto the occupant. Here the occupant must answer `CLSID_SC4_PEDESTRIAN`, since only pedestrians carry that occupant type. The result is the same either way.
    pub fn test_collision_expensive(this: &dyn PedestrianClass, p: &Vector3, dt: f32) -> bool {
        Self::test_collision_expensive_on(&PedMotionOf(this), p, dt)
    }

    /// `test_collision_expensive` over the `PedestrianMotion` seam. The test suite drives it with fakes.
    pub fn test_collision_expensive_on(this: &dyn PedestrianMotion, p: &Vector3, dt: f32) -> bool {
        let t = dt + this.collide_timer();
        this.put_collide_timer(t);
        if !(t >= 500.0) {
            return false;
        }
        this.put_collide_timer(0.0);
        let min = [p.x + -1.0, 0.0 + p.y, -1.0 + p.z];
        let max = [p.x + 1.0, p.y + 2.0, p.z + 1.0];
        let self_occ = this.self_occupant();
        let om = ctx().occupant_manager();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_b_box(&mut list, Some(&min), Some(&max), PEDESTRIAN_OCCUPANT_TYPE, 10);
        let found = list.iter().any(|o| {
            if self_occ.as_ref().is_some_and(|s| same_ptr(s, o)) {
                return false;
            }
            let mut q = [0f32; 3];
            o.get_position(&mut q);
            let dx = q[0] - p.x;
            let dy = q[1] - p.y;
            let dz = q[2] - p.z;
            let dist = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if dist < 1.0 {
                let push = if dist < 0.01 {
                    let x = with_s_random(|r| r.random_double_range_uniform(-0.5, 0.5)).to_f32_lossy();
                    let z = with_s_random(|r| r.random_double_range_uniform(-0.5, 0.5)).to_f32_lossy();
                    Vector3 { x, y: 0.0, z }
                } else {
                    Vector3 { x: dx, y: dy, z: dz }
                };
                this.push_other(o, push);
                return true;
            }
            false
        });
        om.release_occupant_list(&mut list);
        found
    }

    /// Moves forward with collision. The step is the direction scaled to the current speed, times the speed modifier, times `dt`. The direction is kept as is when its squared length is not greater than 0. The new position is the position plus the step, clamped to the traffic network tile unless flag 0x20000 is set.
    /// If there is no collision (tested with `dt`), `move_to(new, dir)` is called and the result is true.
    /// Otherwise, if a push is pending with a nonzero length, the new position plus the push is clamped again, and the collision test with 0.0 decides the same way. The pushed flag is cleared at the end.
    /// The original listing passes 0.0 to the first test. The machine code passes `dt`, and that is followed.
    pub fn move_forward_with_collision(this: &dyn PedestrianClass, dir: &Vector3, dt: f32) -> bool {
        Self::move_forward_with_collision_on(&PedMotionOf(this), dir, dt)
    }

    /// `move_forward_with_collision` over the `PedestrianMotion` seam.
    pub fn move_forward_with_collision_on(this: &dyn PedestrianMotion, dir: &Vector3, dt: f32) -> bool {
        let map = ctx().city().get_traffic_network();
        let speed = this.current_speed();
        let modifier = this.speed_modifier();
        let (mut x, mut y, mut z) = (dir.x, dir.y, dir.z);
        let len2 = z * z + (y * y + x * x);
        if len2 > 0.0 {
            let k = speed * modifier * dt / len2.sqrt();
            x *= k;
            y *= k;
            z *= k;
        }
        let pos = this.position();
        let mut np = Vector3 { x: x + pos.x, y: y + pos.y, z: z + pos.z };
        if !this.check_flag(0x20000) {
            map.as_ref().expect("cISC4TrafficNetworkMap").constrain_vector_to_network_tile(
                &pos,
                &mut np,
                CONSTRAIN_FLAGS,
            );
        }
        let moved = if !Self::test_collision_expensive_on(this, &np, dt) {
            this.move_to_pos(&arr(&np), &arr(dir));
            true
        } else if this.pushed() == 0 {
            false
        } else {
            let push = this.push_vec();
            let plen = (push.z * push.z + (push.x * push.x + push.y * push.y)).sqrt();
            if plen > 0.0 {
                np.x += push.x;
                np.y += push.y;
                np.z += push.z;
                map.as_ref().expect("cISC4TrafficNetworkMap").constrain_vector_to_network_tile(
                    &pos,
                    &mut np,
                    CONSTRAIN_FLAGS,
                );
                if Self::test_collision_expensive_on(this, &np, 0.0) {
                    false
                } else {
                    this.move_to_pos(&arr(&np), &arr(dir));
                    true
                }
            } else {
                false
            }
        };
        this.put_pushed(0);
        moved
    }

    /// The cell of the position: `(int)(x * 0.0625f)`, `(int)(0.0625f * z)` (cvttss2si).
    fn position_cell(&self) -> (i32, i32) {
        let p = self.automaton().position.get();
        (cvttss2si(p.x * 0.0625), cvttss2si(0.0625 * p.z))
    }

    /// Checks that the traffic network tile at the pedestrian's cell has a network occupant.
    pub fn verify_network_occupant(&self) -> bool {
        let (x, z) = self.position_cell();
        let map = ctx().city().get_traffic_network().expect("cISC4TrafficNetworkMap");
        match map.safe_get_tile_info_at_cell(x, z) {
            Some(t) => tile_info_occupant(&t).is_some(),
            None => false,
        }
    }

    /// Riot leader tick. The riot leader state on top holds the cell (at 0x38/0x3c) and the direction (at 0x40).
    /// Off the network: `Remove(false)` is called and the result is false.
    /// On init: a random direction (uniform over 4), the cell set to (-1, -1), and the desired speed set to 1/720 with 0.
    /// Otherwise, on a new cell: the first direction in `RIOT_TRY_DIR`, relative to the current direction, whose neighbouring cell is connected becomes the direction, and that cell is stored. If none is connected, a random direction is chosen.
    /// Then the orientation, plus a random sideways offset in [-1, 1], plus the direction scaled to 0.25, is normalised and passed to `move_forward_with_collision`. Then the attraction is updated. Returns true.
    pub fn do_riot_leader_tick(this: &dyn PedestrianClass, dt: f32, init: bool) -> bool {
        let me = this.pedestrian();
        let state = this.get_state().expect("tAutomataStateRiotLeader");
        if !me.verify_network_occupant() {
            this.remove(false);
            return false;
        }
        let with_state = |f: &mut dyn FnMut(&mut AutomataStateRiotLeader)| {
            let mut b = state.borrow_mut();
            f(b.as_state_mut::<AutomataStateRiotLeader>().expect("tAutomataStateRiotLeader"));
        };
        if init {
            let d = with_s_random(|r| r.random_uint32_uniform(4)).trunc::<u8>();
            with_state(&mut |s| {
                s.byte_40 = d;
                s.value_38 = -1;
                s.value_3c = -1;
            });
            me.set_desired_speed_tween(f32::from_bits(0x3ab6_0b61));
            return true;
        }
        let (cx, cz) = me.position_cell();
        let (sx, sz, sdir) = {
            let mut v = (0, 0, 0u8);
            with_state(&mut |s| v = (s.value_38, s.value_3c, s.byte_40));
            v
        };
        if sx != cx || sz != cz {
            let map = ctx().traffic_network_map();
            let mut ok = false;
            for t in &RIOT_TRY_DIR {
                let dir = (t + i32::from(sdir)) % 4;
                let i = dir.wrap::<usize>();
                if map.connection_exists(
                    RIOT_DIR_X[i] + cx,
                    RIOT_DIR_Z[i] + cz,
                    255,
                    dir.trunc::<u8>(),
                    PathInfoPathType(2),
                ) {
                    with_state(&mut |s| {
                        s.byte_40 = dir.trunc::<u8>();
                        s.value_38 = cx;
                        s.value_3c = cz;
                    });
                    ok = true;
                    break;
                }
            }
            if !ok {
                let d = with_s_random(|r| r.random_uint32_uniform(4)).trunc::<u8>();
                with_state(&mut |s| s.byte_40 = d);
            }
        }
        let o = me.automaton().orientation.get();
        let r = with_s_random(|r| r.random_double_range_uniform(-1.0, 1.0));
        let len2 = o.z * o.z + 0.0 + o.x * o.x;
        let (sx_, sy_, sz_) = if len2 > 0.0 {
            let k = r.to_f32_lossy() / len2.sqrt();
            (-o.z * k, 0.0 * k, k * o.x)
        } else {
            (-o.z, 0.0, o.x)
        };
        let vx = sy_ + o.y;
        let vy = sx_ + o.x;
        let vz = sz_ + o.z;
        let mut dir = 0u8;
        with_state(&mut |s| dir = s.byte_40);
        let mut dx = RIOT_DIR_X[dir as usize].to_f32_lossy();
        let mut dz = RIOT_DIR_Z[dir as usize].to_f32_lossy();
        let dlen2 = dx * dx + 0.0 + dz * dz;
        let dy = if dlen2 > 0.0 {
            let s = 0.25f32 / dlen2.sqrt();
            dx *= s;
            dz *= s;
            0.0 * s
        } else {
            0.0
        };
        let nx = vy + dx;
        let ny = vx + dy;
        let nz = vz + dz;
        let inv = 1.0f32 / (nx * nx + ny * ny + nz * nz).sqrt();
        let d = Vector3 { x: nx * inv, y: ny * inv, z: inv * nz };
        Self::move_forward_with_collision(this, &d, dt);
        this.update_attraction();
        true
    }

    /// Handles a pedestrian entering a state. Returns true if the base traffic automaton's handler already handled it; otherwise acts by state, setting flags via `SetAutomataFlag`. Flags are named by mask.
    /// none: 0x2000 and 0x4000 off.
    /// 1: 0x2000, 0x4000, 0x20000 on.
    /// 2, 3: 0x2000 on, 0x4000 off.
    /// 4: state 2 on, then as 2.
    /// 9: sets the speed tween's desired value to 1/720, with 0, then as 4.
    /// 6: state 2 on, 0x2000 off, `SnapToPath`.
    /// 7: nothing.
    /// 8 (riot leader): sets the speed tween's desired value to 1/720, with 0, state 2, 0x2000 on,
    /// 0x4000 off, then `0x1_0000`, `0x100_0000`, 0x2000000,
    /// `0x1000_0000` on, and `DoRiotLeaderTick(0.0, true)`.
    /// Any other state: 0x4000 and 0x2000 off, `SnapToPath`.
    /// Always returns true.
    pub fn handle_enter_state(this: &dyn PedestrianClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if TrafficAutomaton::handle_enter_state(this.as_traffic_class(), s) {
            return true;
        }
        let on = match s {
            None => false,
            Some(st) => match state_id(st) {
                1 => {
                    this.set_automata_flag(0x2000, true);
                    this.set_automata_flag(0x4000, true);
                    this.set_automata_flag(0x20000, true);
                    return true;
                }
                6 => {
                    this.set_automata_flag(2, true);
                    this.set_automata_flag(0x2000, false);
                    this.snap_to_path();
                    return true;
                }
                8 => {
                    this.pedestrian().set_desired_speed_tween(f32::from_bits(0x3ab6_0b61));
                    this.set_automata_flag(2, true);
                    this.set_automata_flag(0x2000, true);
                    this.set_automata_flag(0x4000, false);
                    this.set_automata_flag(0x1_0000, true);
                    this.set_automata_flag(0x100_0000, true);
                    this.set_automata_flag(0x200_0000, true);
                    this.set_automata_flag(0x1000_0000, true);
                    Self::do_riot_leader_tick(this, 0.0, true);
                    return true;
                }
                9 => {
                    this.pedestrian().set_desired_speed_tween(f32::from_bits(0x3ab6_0b61));
                    this.set_automata_flag(2, true);
                    true
                }
                4 => {
                    this.set_automata_flag(2, true);
                    true
                }
                2 | 3 => true,
                7 => return true,
                _ => {
                    this.set_automata_flag(0x4000, false);
                    this.set_automata_flag(0x2000, false);
                    this.snap_to_path();
                    return true;
                }
            },
        };
        this.set_automata_flag(0x2000, on);
        this.set_automata_flag(0x4000, false);
        true
    }

    /// Leaving the riot leader state (8) clears flag `0x1_0000`; then the traffic automaton base's handling runs.
    pub fn handle_exit_state(this: &dyn PedestrianClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s
            && state_id(st) == 8
        {
            this.set_automata_flag(0x1_0000, false);
        }
        TrafficAutomaton::handle_exit_state(this.as_traffic_class(), s)
    }

    /// If the direction has length > 0, moves forward with collision along its normalized form, then updates attraction. Returns true.
    pub fn do_bee_line_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        Self::do_bee_line_tick_on(&PedMotionOf(this), dt)
    }

    /// The bee-line tick, expressed over the [`PedestrianMotion`] trait.
    pub fn do_bee_line_tick_on(this: &dyn PedestrianMotion, dt: f32) -> bool {
        let d = this.direction();
        let len = (d.z * d.z + (d.x * d.x + d.y * d.y)).sqrt();
        if len > 0.0 {
            let inv = 1.0f32 / len;
            let v = Vector3 { x: d.x * inv, y: d.y * inv, z: d.z * inv };
            Self::move_forward_with_collision_on(this, &v, dt);
        }
        this.update_attraction_slot();
        true
    }

    /// Returns false without a state or its controller. The target is the controller's position. A pending push is scaled by dt / 360 and moves the position (otherwise the position stays); the push is then cleared. The position is constrained to the network tile (limit 3145). Without a collision (checked with `TestCollisionExpensive` using dt), moves to the new position facing flat toward the target. With models and the state's counter, when the first model's frame reaches its count - 1 and there are at least two animation names, plays a randomly chosen one via `PlayAnimByName`. Updates attraction; returns true.
    pub fn do_crowd_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        let me = this.pedestrian();
        let a = me.automaton();
        let Some(state) = this.get_state() else { return false };
        let Some(ctrl) = state_controller(&state) else { return false };
        let mut target = [0f32; 3];
        let pos = a.position.get();
        let mut np = pos;
        ctrl.get_position(&mut target);
        let dx = target[0] - pos.x;
        let dy = target[1] - pos.y;
        let dz = target[2] - pos.z;
        if me.pushed() != 0 {
            let mut push = me.push_vector();
            let len2 = push.z * push.z + (push.x * push.x + push.y * push.y);
            if len2 > 0.0 {
                let k = 0.002_777_777_8f32 * dt / len2.sqrt();
                push = Vector3 { x: push.x * k, y: push.y * k, z: push.z * k };
                me.put_push_vector(push);
            }
            np = Vector3 { x: push.x + pos.x, y: push.y + pos.y, z: push.z + pos.z };
            me.put_pushed(0);
        }
        let map = ctx().city().get_traffic_network().expect("cISC4TrafficNetworkMap");
        map.constrain_vector_to_network_tile(&pos, &mut np, CONSTRAIN_FLAGS);
        if !Self::test_collision_expensive(this, &np, dt) {
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            let inv = 1.0f32 / len;
            let dir = [dx * inv, 0.0, inv * dz];
            this.move_to(Some(&arr(&np)), Some(&dir));
        }
        let first = a.models.borrow().first().cloned();
        if let Some(m) = first
            && state.borrow().base().cleared_30 != 0
        {
            let frame = m.get_frame();
            let count = m.get_frame_count();
            if frame >= count.wrapping_sub(1) {
                let names = crowd_state_anim_names(&state);
                let n = names.len().trunc::<u32>();
                if n >= 2 {
                    let i = with_s_random(|r| r.random_uint32_uniform(n));
                    this.play_anim_by_name(&names[i as usize]);
                }
            }
        }
        this.update_attraction();
        true
    }

    /// Without a state or controller, pops the state and returns true. Otherwise runs the controller's state tick (state id, dt), then the traffic automaton's straight-line tick with dt. Once stopped (flag 32), faces the controller's position (flattened) and plays `idle`. Updates attraction; returns true.
    pub fn do_queue_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        let state = this.get_state();
        let ctrl = state.as_ref().and_then(state_controller);
        let (Some(state), Some(ctrl)) = (state, ctrl) else {
            this.pop_state();
            return true;
        };
        let me_a: Option<Rc<dyn AutomatonInterface>> = this.me_automaton();
        ctrl.handle_state_tick(me_a.as_ref(), state_id(&state), dt);
        TrafficAutomaton::do_straight_line_tick(this.as_traffic_class(), dt);
        if this.check_automata_flag(32) {
            let mut t = [0f32; 3];
            ctrl.get_position(&mut t);
            let pos = this.automaton().position.get();
            let dx = t[0] - pos.x;
            let dy = t[1] - pos.y;
            let dz = t[2] - pos.z;
            let inv = 1.0f32 / (dx * dx + dy * dy + dz * dz).sqrt();
            this.set_orientation(&[dx * inv, 0.0, inv * dz]);
            this.play_anim_by_name(&EngineString::from_str("idle"));
        }
        this.update_attraction();
        true
    }

    /// Without a path, snapping to the path must succeed. Runs the path tick; at the destination, the controller's occupant and position give the strike area: the lot at that cell, or the occupant's bounding cells, grown by one. With a traffic manager and a network occupant known to the traffic network: when the neighbor tile across the path key's exit lies in the area, starts a trip on it through each other edge until one works; otherwise starts a trip back on the stored path with entry and exit edges swapped, and recalculates the path offset. Any failure returns false. Updates attraction; returns true.
    pub fn do_strike_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        if this.traffic().path.borrow().is_none() && !traffic_snap_to_path(this.as_traffic_class()) {
            return false;
        }
        this.do_path_tick(dt);
        if this.get_reached_destination() {
            let state = this.get_state().expect("GetState");
            let Some(ctrl) = state_controller(&state) else { return false };
            if ctrl.get_occupant().is_none() {
                return false;
            }
            let mut tp = [0f32; 3];
            ctrl.get_position(&mut tp);
            let city = ctx().city();
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(tp[0], tp[2], &mut cx, &mut cz);
            let mut rect = GridRect::<i32>::default();
            match ctx().lot_manager().get_lot(cx, cz, false) {
                Some(lot) => lot.get_bounding_rect(&mut rect),
                None => ctrl.get_occupant().expect("controller occupant").get_bounding_city_cells(&mut rect),
            }
            rect.x1 = rect.x1.wrapping_sub(1);
            rect.y1 = rect.y1.wrapping_sub(1);
            rect.x2 = rect.x2.wrapping_add(1);
            rect.y2 = rect.y2.wrapping_add(1);
            let map = city.get_traffic_network();
            let mgr = Self::get_traffic_automata_manager_iface();
            let occ = this.traffic().network_occupant.borrow().clone();
            let fail = match (mgr, occ) {
                (Some(_), Some(occ)) => {
                    let map = map.expect("cISC4TrafficNetworkMap");
                    if map.get_tile_info_by_network(Some(&occ)).is_none() {
                        true
                    } else {
                        let key = this.get_path_key();
                        match map.get_tile_info_at_neighbor_edge(
                            Some(&occ),
                            key.trunc::<u8>(),
                            false,
                            PathInfoPathType(0),
                        ) {
                            None => true,
                            Some(tile) => match tile_info_occupant(&tile) {
                                None => true,
                                Some(next) => {
                                    let ptype = key >> 24 & 0xf;
                                    let mut np = [0f32; 3];
                                    next.as_occupant().expect("AsOccupant").get_position(&mut np);
                                    let (mut nx, mut nz) = (0i32, 0i32);
                                    city.position_to_cell(np[0], np[2], &mut nx, &mut nz);
                                    if rect.y2 >= nz && rect.x1 <= nx && rect.y1 <= nz && rect.x2 >= nx {
                                        let back = (key.trunc::<u8>()).wrapping_add(2) & 3;
                                        let hi = ptype << 24 | key & 0xff_0000 | u32::from(back) << 8;
                                        let mut e = key.trunc::<u8>();
                                        let mut k = key;
                                        let mut ok = false;
                                        loop {
                                            if e != back {
                                                ok = this.start_trip(Some(&next), k, true);
                                            }
                                            e = e.wrapping_add(1) & 3;
                                            if e == key.trunc::<u8>() {
                                                break;
                                            }
                                            k = u32::from(e) | hi;
                                            if ok {
                                                break;
                                            }
                                        }
                                        !ok
                                    } else {
                                        let rev =
                                            (key >> 8 & 0xff) | (key & 0xff_0000 | (key << 8 & 0xffff)) | ptype << 24;
                                        this.start_trip(Some(&occ), rev, true);
                                        this.recalculate_path_offset();
                                        false
                                    }
                                }
                            },
                        }
                    }
                }
                _ => true,
            };
            if fail {
                return false;
            }
        }
        this.update_attraction();
        true
    }

    /// Without a leader, takes the topmost follower state (9) with a controller occupant as leader, releasing the previous one first. If there is still none, updates attraction and returns true. Off the network: removes it and returns false. Direction is the orientation plus a random sideways offset in [-0.6, 0.6], or, with a push pending, random x and z in [-1, 1] with y 0. If farther than 10 from the leader, adds 1/64 of the way to it. Normalized. Sets desired speed 1/360, moves forward with collision, updates attraction; returns true.
    pub fn do_riot_follower_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        let me = this.pedestrian();
        let a = me.automaton();
        if a.leader.borrow().is_none() {
            let stack: Vec<_> = a.state_stack.borrow().clone();
            for s in stack.iter().rev() {
                if state_id(s) != 9 {
                    continue;
                }
                let Some(ctrl) = state_controller(s) else { continue };
                if let Some(o) = ctrl.get_occupant() {
                    a.leader.borrow_mut().take();
                    let l = o.as_automaton();
                    *a.leader.borrow_mut() = l;
                    break;
                }
            }
            if a.leader.borrow().is_none() {
                this.update_attraction();
                return true;
            }
        }
        if !me.verify_network_occupant() {
            this.remove(false);
            return false;
        }
        let o = a.orientation.get();
        let (mut x, mut y, mut z);
        if me.pushed() == 0 {
            let r = with_s_random(|r| r.random_double_range_uniform(-0.6, 0.6));
            let len2 = o.x * o.x + (o.z * o.z + 0.0);
            let (px, py, pz) = if len2 > 0.0 {
                let k = r.to_f32_lossy() / len2.sqrt();
                (-o.z * k, 0.0 * k, k * o.x)
            } else {
                (-o.z, 0.0, o.x)
            };
            y = py + o.y;
            x = px + o.x;
            z = pz + o.z;
        } else {
            x = with_s_random(|r| r.random_double_range_uniform(-1.0, 1.0)).to_f32_lossy();
            z = with_s_random(|r| r.random_double_range_uniform(-1.0, 1.0)).to_f32_lossy();
            y = 0.0;
        }
        let mut lp = [0f32; 3];
        a.leader.borrow().as_ref().expect("leader").get_position(&mut lp);
        let pos = a.position.get();
        let dx = lp[0] - pos.x;
        let dz = lp[2] - pos.z;
        if (dx * dx + 0.0 + dz * dz).sqrt() > 10.0 {
            let ax = dx * 0.015625;
            let az = dz * 0.015625;
            x += ax;
            y += 0.0;
            z += az;
        }
        let inv = 1.0f32 / (x * x + y * y + z * z).sqrt();
        let d = Vector3 { x: x * inv, y: y * inv, z: inv * z };
        me.set_desired_speed_tween(f32::from_bits(0x3b36_0b61));
        Self::move_forward_with_collision(this, &d, dt);
        this.update_attraction();
        true
    }

    /// For the topmost ignite state (12) with a controller occupant: the fire disaster manager ignites that occupant and sets its cause to 2. Then `SetState(1, null, -1.0, false, 0, 0, null)`. Returns true.
    pub fn do_ignite_tick(this: &dyn PedestrianClass, _dt: f32) -> bool {
        let stack: Vec<_> = this.automaton().state_stack.borrow().clone();
        for s in stack.iter().rev() {
            if state_id(s) != 12 {
                continue;
            }
            let Some(ctrl) = state_controller(s) else { continue };
            if let Some(occ) = ctrl.get_occupant() {
                if let Some(layer) = ctx().city().get_disaster_layer() {
                    let dm = layer.get_disaster_manager(DISASTER_FIRE_ID);
                    let fire = dm.and_then(|d| d.as_fire_manager()).expect("cISC4DisasterManagerFire");
                    fire.ignite_occupant(Some(&occ));
                    fire.set_cause(2);
                }
                break;
            }
        }
        this.set_state(1, None, -1.0, false, 0, 0, None);
        true
    }

    /// Returns false on an empty stack. Defers to the traffic automaton base when it handles the top state. Otherwise by top state: 2 bee line (true), 3 crowd, 4 queue (true), 6 strike, 8 riot leader, 9 riot follower, 12 ignite (true); others false.
    pub fn do_state_tick(this: &dyn PedestrianClass, dt: f32) -> bool {
        if this.automaton().state_stack.borrow().is_empty() {
            return false;
        }
        if TrafficAutomaton::do_state_tick(this.as_traffic_class(), dt) {
            return true;
        }
        let Some(s) = this.get_state() else { return false };
        match state_id(&s) {
            2 => {
                Self::do_bee_line_tick(this, dt);
                true
            }
            3 => Self::do_crowd_tick(this, dt),
            4 => {
                Self::do_queue_tick(this, dt);
                true
            }
            6 => Self::do_strike_tick(this, dt),
            8 => Self::do_riot_leader_tick(this, dt, false),
            9 => Self::do_riot_follower_tick(this, dt),
            12 => {
                Self::do_ignite_tick(this, dt);
                true
            }
            _ => false,
        }
    }

    /// Releases the network occupant. Rioters (state 8 or 9) stop there; others continue with the traffic automaton base's handling.
    pub fn handle_network_occupant_removed(this: &dyn PedestrianClass) {
        this.traffic().network_occupant.borrow_mut().take();
        if let Some(s) = this.get_state()
            && state_id(&s) & !1 == 8
        {
            return;
        }
        this.traffic().handle_network_occupant_removed(this.as_traffic_class());
    }

    /// Adds dt to the animation clock. If stopped (flag 32) without flags 0x2000 or 2, or the simulator is paused and not emergency paused, nothing more happens. Otherwise sets the auto frame rate to 0.01 on every model and advances each by dt. With callbacks and models, when the first model reaches its last frame, sends callback message 1, 0. Returns true.
    pub fn update_animation(this: &dyn PedestrianClass, dt: f32) -> bool {
        let me = this.pedestrian();
        let a = me.automaton();
        a.put_animation_time(a.rd(|s| s.animation_time) + dt);
        if !this.check_automata_flag(0x2000) && !this.check_automata_flag(2) && this.check_automata_flag(32) {
            return true;
        }
        let sim = ctx().simulator();
        if sim.is_paused() && !sim.is_emergency_paused() {
            return true;
        }
        me.put_anim_frame_rate(f32::from_bits(0x3c23_d70a));
        let models = a.models_snapshot();
        for m in models.iter() {
            m.set_auto_frame_rate(me.anim_frame_rate());
            m.do_auto_frame_update(dt);
        }
        if a.callbacks.borrow().is_empty() {
            return true;
        }
        let Some(m) = models.first() else { return true };
        let frame = m.get_frame();
        let count = m.get_frame_count();
        if frame < count.wrapping_sub(1) {
            return true;
        }
        this.send_callback_msg(1, 0);
        true
    }

    /// Computes the orientation toward the given point; see [`orientation_toward`].
    pub fn update_orientation(&self, p: &Vector3, out: &mut Vector3) {
        *out = orientation_toward(&self.automaton().position.get(), p);
    }

    /// Sets the path offset to a random value within the configured tuning range.
    pub fn recalculate_path_offset(&self) {
        let (lo, hi) = with_tuning_params(|t| (t.floats_1a4[0], t.floats_1a4[1]));
        let r = with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi)));
        self.base.put_path_offset(r.to_f32_lossy());
    }

    /// Plays the `idle` animation; returns true.
    pub fn handle_stopped(this: &dyn PedestrianClass) -> bool {
        this.play_anim_by_name(&EngineString::from_str("idle"));
        true
    }

    /// Writes version 5, then the traffic automaton base's data and, if that succeeded, the pedestrian's own fields: the push flag, the push scale, the animation rate (Float32), and a Uint32 field. Returns whether no error occurred.
    pub fn write(this: &dyn PedestrianClass, os: &dyn OStream) -> bool {
        let me = this.pedestrian();
        os.set_uint16(5);
        if traffic_write(this.as_traffic_class(), os) {
            os.set_uint8(u8::from(me.pushed() != 0));
            ::av_lib::load_save_help::write_s3d_vector3(os, &me.push_vector());
            os.set_float32(me.anim_frame_rate());
            os.set_uint32(me.crowd_reaction().cast_unsigned());
        }
        !os.get_error()
    }

    /// Accepts only version 5, otherwise returns false. Reads the traffic automaton base's data and, if that succeeded, the same fields in the order they were written. Returns whether no error occurred.
    pub fn read(this: &dyn PedestrianClass, is: &dyn IStream) -> bool {
        let me = this.pedestrian();
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 5 {
            return false;
        }
        if traffic_read(this.as_traffic_class(), is) {
            let mut b = 0u8;
            is.get_uint8(&mut b);
            me.put_pushed(u8::from(b != 0));
            let mut v = me.push_vector();
            ::av_lib::load_save_help::read_s3d_vector3(is, &mut v);
            me.put_push_vector(v);
            let mut f = me.anim_frame_rate();
            is.get_float32(&mut f);
            me.put_anim_frame_rate(f);
            let mut u = 0u32;
            is.get_uint32(&mut u);
            me.put_crowd_reaction(u.cast_signed());
        }
        !is.get_error()
    }

    /// Returns the city's pedestrian manager.
    pub fn get_traffic_automata_manager_iface() -> Option<Rc<dyn AutomataManagerInterface>> {
        ctx().city().get_pedestrian_manager()
    }

    /// Returns the traffic automata manager as the class trait's accessor expects it.
    pub fn get_traffic_automata_manager() -> Option<Rc<dyn TrafficAutomataManagerOps>> {
        Self::get_traffic_automata_manager_iface().map(|m| as_traffic_manager(&m))
    }

    /// Returns false if the automaton has flag 0x4000. Sets the reaction state to 2 for data 0, otherwise 1; sets speed to 1.0; moves to its position facing flat toward `p`. Returns true.
    pub fn handle_crowd_reaction_event(this: &dyn PedestrianClass, p: &Vector3, reaction_kind: u32) -> bool {
        if this.check_automata_flag(0x4000) {
            return false;
        }
        let me = this.pedestrian();
        me.put_crowd_reaction(if reaction_kind < 1 { 2 } else { 1 });
        this.set_speed(me.automaton().rd(|s| s.default_speed), 1.0);
        let pos = me.automaton().position.get();
        let d = [p.x - pos.x, 0.0, p.z - pos.z];
        this.move_to(Some(&arr(&pos)), Some(&d));
        true
    }
}

/// Direction from `pos` to `p`, with y taken as zero (NaN for a non-finite y). The squared length is (dx² + dy²) + dz²; within the orientation epsilon (false for NaN) the result is (0, 0, 1), otherwise it is normalized by 1.0 / len.
pub fn orientation_toward(pos: &Vector3, p: &Vector3) -> Vector3 {
    let dx = subss(p.x, pos.x);
    let dy = subss(pos.y, pos.y);
    let dz = subss(p.z, pos.z);
    let len = addss(addss(mulss(dx, dx), mulss(dy, dy)), mulss(dz, dz)).sqrt();
    if ORIENTATION_EPSILON >= len {
        return Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    }
    let inv = 1.0f32 / len;
    Vector3 { x: mulss(dx, inv), y: mulss(dy, inv), z: mulss(dz, inv) }
}

/// x86 SSE gives the "real indefinite" NaN (0xffc00000) for an invalid operation (inf - inf,
/// 0 * inf); `AArch64` gives 0x7fc00000. NaN operands propagate the same way on both.
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// `subss`.
fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}

/// `addss`.
fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}

/// `mulss`.
fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}

// ---------------------------------------------------------------------------------------------
// PedestrianManager (this sheet: constructor, Init, Shutdown, DoMessage,
// HandleCrowdReactionEvent; the rest is R-O1-03b)
// ---------------------------------------------------------------------------------------------

/// Plain-data state of [`PedestrianManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PedestrianManagerState {
    /// The class id of the automata it makes (the pedestrian class id).
    pub automaton_clsid: u32,
}

impl Default for PedestrianManagerState {
    fn default() -> Self {
        PedestrianManagerState { automaton_clsid: CLSID_PEDESTRIAN }
    }
}

plain_state_accessors!(PedestrianManager, st, {
    automaton_clsid / put_automaton_clsid: u32,
});

/// The pedestrian manager, built on the traffic automata manager.
pub struct PedestrianManager {
    /// The automata manager part.
    pub automata: Rc<AutomataManager>,
    /// The traffic automata manager part.
    pub traffic: TrafficAutomataManager,
    /// The class of the automata it makes (the pedestrian class id); `AutomataManager` has
    /// no field for it yet.
    pub(crate) st: RefCell<PedestrianManagerState>,
    /// `this` (the COM faces of `manager_leaves`: the interface lookup hands out the object itself).
    pub(crate) me: Weak<Self>,
}

impl PedestrianManager {
    /// Constructs the traffic part first, so both parts are fully built. Then sets fixed defaults: 0x17, 0x4001 (written as one 8-byte store), 0x896e75af, default path type 2, layer list 1, 7 and 8, current layer the first node, and a scale of 1.0.
    /// Its overrides for the relevant virtual methods are this class's own. The object passes itself as `this` to the traffic part's methods that call them, so those calls reach these overrides.
    pub fn new(automata: Rc<AutomataManager>, mut traffic: TrafficAutomataManager) -> Rc<Self> {
        automata.put_exemplar_type(0x17);
        automata.put_default_group(0x4001);
        traffic.put_default_path_type(2);
        {
            let mut l = traffic.layers.borrow_mut();
            for layer in [1u32, 7, 8] {
                l.push(LayerUpdate { layer, elapsed: 0.0 });
            }
        }
        traffic.put_current_layer(0);
        traffic.put_crime_density_scale(1.0);
        let pm = Rc::new_cyclic(|me: &Weak<Self>| {
            // The traffic part's `(*this)->slot` calls go to this object's vtable.
            let this: Weak<dyn AutomataManagerInterface> = me.clone();
            traffic.me = Some(this);
            Self { automata, traffic, st: RefCell::new(PedestrianManagerState::default()), me: me.clone() }
        });
        PEDESTRIAN_MANAGERS.with(|s| s.publish(&pm));
        pm
    }

    /// Returns true if already initialized. Otherwise initializes the traffic part; when a message server is present, registers the crowd-reaction notification. Then calls `HandleTuningParametersChanged` and `HandleRenderPropertiesChanged` through the vtable. Returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if self.automata.rd(|s| s.initialized) {
            return true;
        }
        self.traffic.init(this);
        if let Some(ms) = sl_ms2() {
            ms.subscribe::<msg::CrowdReaction>(target);
        }
        this.handle_tuning_parameters_changed();
        this.handle_render_properties_changed();
        true
    }

    /// Returns true if not initialized. Otherwise removes the crowd-reaction notification from the message server and shuts down the traffic part. Returns true.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if !self.automata.rd(|s| s.initialized) {
            return true;
        }
        if let Some(ms) = sl_ms2() {
            ms.unsubscribe::<msg::CrowdReaction>(target);
        }
        self.traffic.shutdown(this);
        true
    }

    /// Message 0x230e27ac: reads its void2 and data1 values, discards them, and returns false. Message 0xa9e3b6e2 (crowd reaction): calls `HandleCrowdReactionEvent` with the message's object as an occupant, data1 and data2, and returns true. Anything else goes to the base manager's `DoMessage`.
    pub fn do_message(&self, this: &dyn AutomataManagerInterface, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::Cheat(_) => {
                let _ = msg.get_unknown();
                let _ = msg.get_data(1);
                false
            }
            msg::CrowdReaction(_) => {
                let occ = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg);
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                self.handle_crowd_reaction_event(occ.as_ref(), d1, d2);
                true
            }
            _ => self.automata.do_message_2(this, msg),
        })
    }

    /// Takes the occupant's position. For each automaton in the list strictly within `radius` (compared as squared distance dz² + (dx² + dy²)) and without flag 0x4000, calls its crowd reaction with the position and data, counting those that returned true. Then sends a crowd-reaction message through the message server carrying the occupant, data1 = data and data2 = the count. Returns true.
    pub fn handle_crowd_reaction_event(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        reaction_kind: u32,
        radius: u32,
    ) -> bool {
        let occ = occ.expect("cISC4Occupant (the original does not test)");
        let mut c = [0f32; 3];
        occ.get_position(&mut c);
        let center = vec3(&c);
        let r = radius.to_f32_lossy();
        let mut count: i32 = 0;
        let list: Vec<Rc<dyn AutomatonInterface>> = self.automata.automata.borrow().clone();
        for a in &list {
            let mut p = [0f32; 3];
            a.get_position(&mut p);
            let dx = p[0] - center.x;
            let dy = p[1] - center.y;
            let dz = p[2] - center.z;
            let dist = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if r > dist && !a.check_automata_flag(0x4000) {
                let ped =
                    crate::automata::automaton_class_of(a).and_then(|c| c.as_pedestrian()).expect("cSC4Pedestrian");
                count += i32::from(Pedestrian::handle_crowd_reaction_event(
                    ped.as_pedestrian_class(),
                    &center,
                    reaction_kind,
                ));
            }
        }
        sl_ms2().expect("SL::spMS2").send(&msg::CrowdReactionResult {
            occupant: Some(occ.clone()),
            data1: reaction_kind,
            result: i64::from(count).cast_unsigned(),
        });
        true
    }
}

// ---------------------------------------------------------------------------------------------
// PedestrianManager, the rest, and PedestrianOneShot (sheet R-O1-03b)
// ---------------------------------------------------------------------------------------------

/// The pedestrian manager's class ID; its interface answers this object for that ID.
pub const CLSID_PEDESTRIAN_MANAGER: u32 = 0xc98f_9d17;
/// The one-shot's class ID; its interface lookup also answers this object for it.
pub const CLSID_PEDESTRIAN_ONE_SHOT: u32 = 0xaa09_dc28;
/// Building property holding the automata groups that `HandleNewBuilding` dispatches (Uint32 array).
pub const PROP_BUILDING_PEDESTRIAN_GROUPS: u32 = 0xe9ae_e3dc;
/// Building property holding the count per group (Uint8 array).
pub const PROP_BUILDING_PEDESTRIAN_COUNTS: u32 = 0xe9ae_e3dd;
/// Automaton property holding the one-shot's play count range (two Uint8 values).
pub const PROP_ONE_SHOT_ANIM_COUNT: u32 = 0xea95_8845;
/// The auto frame rate the one-shot's Init gives its models.
pub const ONE_SHOT_FRAME_RATE: f32 = 0.01;
/// Index of the float render property for pedestrian density.
pub const RENDER_FLOAT_PEDESTRIAN_DENSITY: u32 = 13;
/// Index of the int render property for pedestrian zoom; the stored zoom is this value plus 255.
pub const RENDER_INT_PEDESTRIAN_ZOOM: u32 = 14;

/// The methods of the automata manager interface that the manager's handlers call on `this`:
/// `set_max_count` and `handle_view_zoom_changed`. The impl for `dyn AutomataManagerInterface` is the
/// game's; the tests answer with a fake.
pub trait PedestrianManagerThis {
    /// Sets the maximum count to an integer (`set_max_count`).
    fn set_max_count(&self, n: i32);
    /// Handles a view zoom change with two integers (`handle_view_zoom_changed`).
    fn handle_view_zoom_changed(&self, zoom: i32, other: i32) -> bool;
}

impl PedestrianManagerThis for dyn AutomataManagerInterface {
    fn set_max_count(&self, n: i32) {
        AutomataManagerInterface::set_max_count(self, n);
    }
    fn handle_view_zoom_changed(&self, zoom: i32, other: i32) -> bool {
        AutomataManagerInterface::handle_view_zoom_changed(self, zoom, other)
    }
}

/// Creates the pedestrian automaton the manager keeps, as the assembled [`crate::automata_leaves::SC4PedestrianCom`] leaf, with a zero key. The manager is not stored, so the leaf's `new()` gives the same object. Allocated via `Rc` rather than a pool allocator.
fn new_pedestrian_automaton(_m: &PedestrianManager) -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4PedestrianCom::new()
}

/// Computes `commotion / 50 + 1`, with no clamp (the traffic manager clamps to [0, 0.5]).
pub fn commotion_multiplier(commotion: f32) -> f32 {
    addss(commotion / 50.0, 1.0)
}

/// Computes count * density rounded to the nearest integer (ties to even), using the 1.5 * 2^23 rounding trick; valid for |x| < 2^22.
pub fn render_max_count(count: u32, density: f32) -> i32 {
    let v = addss(mulss(count.to_f32_lossy(), density), 12_582_912.0);
    v.to_bits().wrapping_add(0xb4c0_0000).cast_signed()
}

impl PedestrianManager {
    /// If the IID is the pedestrian manager's class ID, returns this object (with `AddRef`); anything else goes to the base manager's the interface lookup, with the base offset.
    pub fn query_interface(&self, iid: u32) -> Option<usize> {
        if iid == CLSID_PEDESTRIAN_MANAGER {
            self.automata.add_ref();
            return Some(0);
        }
        self.automata.query_interface(iid)
    }

    /// Returns the pedestrian manager's class ID.
    pub fn get_gz_clsid(&self) -> u32 {
        CLSID_PEDESTRIAN_MANAGER
    }

    /// Has no logic of its own; dropping it drops the fields, including the traffic-manager base.
    pub fn drop_note() {}

    /// Reads the building's groups property (0xe9aee3dc, Uint32) and counts property (0xe9aee3dd, Uint8), both requested before any test. Without groups, returns true.
    /// Otherwise reads the groups value, then the counts value, and dispatches pedestrians via [`Self::dispatch_building_pedestrians`] using the traffic automata manager's response (the class does not override it) on the building's occupant. Returns true.
    /// Neither the building nor its property holder is null-checked, so a missing one panics here.
    pub fn handle_new_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        let b = b.expect("cISC4BuildingOccupant* (the original does not test)");
        let holder = b.as_occupant().as_property_holder().expect("AsPropertyHolder (the original does not test)");
        let groups = holder.get_property(PROP_BUILDING_PEDESTRIAN_GROUPS);
        let counts = holder.get_property(PROP_BUILDING_PEDESTRIAN_COUNTS);
        let Some(groups) = groups else { return true };
        let gv = groups.get_property_value();
        let gp = gv.uint32_values();
        let cv = counts.map(|c| c.get_property_value());
        let count_values: Option<Vec<u8>> = cv.as_ref().map(|v| v.uint8_values());
        let counts: Option<&[u8]> = count_values.as_deref();
        let group = |i: usize| gp[i];
        self.dispatch_building_pedestrians(
            &|| gv.get_count(),
            &group,
            counts,
            &mut |g, n, spawn, realistic_group_allowed, flags| {
                let occ = b.as_occupant();
                self.traffic.dispatch_response_automata(g, Some(&occ), n, spawn, realistic_group_allowed, flags);
            },
        );
        true
    }

    /// Does nothing when the group count is 0. The group count is re-read after every call.
    /// For each group i, stops once the automata count has reached the maximum (unsigned comparison). The count used is counts[i] when a counts property is present and i is below its length, otherwise 1. Calls dispatch(group, count, false, 2, 2) (spawn false, f15 2, flags 2), and continues while count > i + 1.
    pub fn dispatch_building_pedestrians(
        &self,
        group_count: &dyn Fn() -> u32,
        group: &dyn Fn(usize) -> u32,
        counts: Option<&[u8]>,
        dispatch: &mut dyn FnMut(u32, u32, bool, u8, u32),
    ) {
        if group_count() == 0 {
            return;
        }
        let mut i: u64 = 0;
        loop {
            if self.automata.rd(|s| s.automata_count).cast_unsigned()
                >= self.automata.rd(|s| s.max_count).cast_unsigned()
            {
                return;
            }
            let count = match counts {
                Some(c) if (i.wrap::<usize>()) < c.len() => u32::from(c[i.wrap::<usize>()]),
                _ => 1,
            };
            dispatch(group(i.wrap::<usize>()), count, false, 2, 2);
            i += 1;
            if group_count() <= i.trunc::<u32>() {
                return;
            }
        }
    }

    /// A null automaton is created here (a pedestrian with this manager and a zero key), unless the automata count has reached the maximum (unsigned comparison), in which case returns false. Then delegates to the base `AddAutomaton`.
    pub fn add_automaton(&self, this: &dyn AutomataManagerInterface, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let made;
        let a = if let Some(a) = a {
            a
        } else {
            if self.automata.rd(|s| s.automata_count).cast_unsigned()
                >= self.automata.rd(|s| s.max_count).cast_unsigned()
            {
                return false;
            }
            made = new_pedestrian_automaton(self);
            &made
        };
        self.automata.add_automaton(this, Some(a))
    }

    /// Sets the max count from the tuning parameters via `set_max_count`, then sets a manager field to the tuning byte. Returns true.
    pub fn handle_tuning_parameters_changed<H: PedestrianManagerThis + ?Sized>(&self, this: &H) -> bool {
        let n = with_tuning_params(|t| t.int_params[5]);
        this.set_max_count(n.cast_signed());
        self.automata.put_min_zoom(with_tuning_params(|t| t.bytes_154[1]));
        true
    }

    /// Without render properties, returns true. Otherwise calls [`Self::handle_render_properties_changed_with`] with the zoom and rotation from the view utilities.
    pub fn handle_render_properties_changed<H: PedestrianManagerThis + ?Sized>(&self, this: &H) -> bool {
        let Some(rp) = ctx().try_render_properties() else { return true };
        self.handle_render_properties_changed_with(this, &*rp, &|| {
            let (mut zoom, mut rotation) = (0, 0);
            ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
            (zoom, rotation)
        })
    }

    /// Sets the max count to `render_max_count(tuning, FloatValue(13))`, sets a manager field to IntValue(14) + 255 (low byte), then calls the view-zoom handler with the zoom and -1. Returns
    /// true.
    pub fn handle_render_properties_changed_with<H: PedestrianManagerThis + ?Sized>(
        &self,
        this: &H,
        rp: &dyn RenderPropertiesInterface,
        zoom_and_rotation: &dyn Fn() -> (i32, i32),
    ) -> bool {
        let count = with_tuning_params(|t| t.int_params[5]);
        this.set_max_count(render_max_count(count, rp.float_value(RENDER_FLOAT_PEDESTRIAN_DENSITY)));
        self.automata.put_min_zoom(rp.int_value(RENDER_INT_PEDESTRIAN_ZOOM).wrapping_add(255).trunc::<u8>());
        let (zoom, _rotation) = zoom_and_rotation();
        this.handle_view_zoom_changed(zoom, -1);
        true
    }

    // These three hooks are virtual; the traffic side calls them through the v_* dispatchers, which reach these bodies via the TrafficManagerVirtuals impl below (installed by new).
    // Layers 1 and 7 use their own curve in the tuning parameters; other layers use the traffic manager's. The curve matches the traffic manager's.
    pub fn get_edge_density_curve(&self, layer: u32) -> u32 {
        if layer == 1 || layer == 7 {
            return 0x100;
        }
        self.traffic.get_edge_density_curve(layer)
    }

    /// Layers 1 and 7 use their own float in the tuning parameters; other layers use the traffic manager's. Tuning parameters are reached through
    /// the base.
    pub fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        if layer == 1 || layer == 7 {
            return self.traffic.base.tuning_params().floats_120[0];
        }
        self.traffic.get_max_autos_per_second(layer)
    }

    /// Returns the tuning-parameter offset of the float read by `get_max_autos_per_second`.
    pub fn get_max_autos_per_second_offset(&self, layer: u32) -> u32 {
        if layer == 1 || layer == 7 {
            return 0x120;
        }
        self.traffic.get_max_autos_per_second_offset(layer)
    }

    /// Returns 1.0 unless `emergency_paused` is set. Otherwise returns the multiplier from the controller manager's composite attraction commotion for occ.
    pub fn get_commotion_multiplier(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, _layer: u32) -> f32 {
        if self.automata.rd(|s| s.emergency_paused) == 0 {
            return 1.0;
        }
        let cm = self
            .automata
            .controller_manager
            .borrow()
            .clone()
            .expect("cSC4AutomataManager +0xb00 (the original does not test)");
        commotion_multiplier(cm.get_composite_attraction_commotion(occ))
    }
}

/// The pedestrian manager, as seen by the traffic automaton through its manager pointer: the embedded `traffic` field answers.
impl TrafficAutomataManagerOps for PedestrianManager {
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

impl TrafficManagerVirtuals for PedestrianManager {
    fn get_edge_density_curve(&self, layer: u32) -> u32 {
        PedestrianManager::get_edge_density_curve(self, layer)
    }
    fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        PedestrianManager::get_max_autos_per_second(self, layer)
    }
    fn get_commotion_multiplier(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, layer: u32) -> f32 {
        PedestrianManager::get_commotion_multiplier(self, occ, layer)
    }
}

/// Plain-data state of [`PedestrianOneShot`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PedestrianOneShotState {
    /// The plays left (in the pedestrian's tail padding); 5 at first.
    pub anim_count: u8,
}

impl Default for PedestrianOneShotState {
    fn default() -> Self {
        PedestrianOneShotState { anim_count: 5 }
    }
}

plain_state_accessors!(PedestrianOneShot, st, {
    anim_count / put_anim_count: u8,
});

/// A pedestrian that plays its animation a set number of extra times, then removes itself.
/// Dropping it drops the traffic automaton part and then its fields.
pub struct PedestrianOneShot {
    /// The pedestrian part.
    pub base: Pedestrian,
    /// The plain-data members (the plays left).
    pub(crate) st: RefCell<PedestrianOneShotState>,
}

/// The virtual methods this type adds, plus its object glue.
pub trait PedestrianOneShotClass: PedestrianClass {
    /// The embedded class.
    fn one_shot(&self) -> &PedestrianOneShot;
    /// The object as this trait.
    fn as_one_shot_class(&self) -> &dyn PedestrianOneShotClass;
    /// This one-shot as the `Rc` the interface lookup hands out.
    fn me_one_shot(&self) -> Option<Rc<dyn PedestrianOneShotClass>>;
    framework::delegate! { to self.one_shot();
        /// Returns how many animation plays are left.
        fn get_anim_count(&self) -> u8;
        /// Sets how many animation plays are left.
        fn set_anim_count(&self, n: u8);
    }
}

/// The model calls of the one-shot's Init/DoAnimationTick (ModelInstanceAnimatedInterface slots 30,
/// 31, 33, 34).
pub trait OneShotModel {
    /// Returns the current frame (`get_frame`).
    fn get_frame(&self) -> i32;
    /// Returns the number of frames (`get_frame_count`).
    fn get_frame_count(&self) -> i32;
    /// Sets the auto frame rate from a float.
    fn set_auto_frame_rate(&self, rate: f32) -> i32;
    /// Runs the automatic frame update for a float time step.
    fn do_auto_frame_update(&self, dt: f32) -> i32;
}

impl OneShotModel for dyn ModelInstanceAnimatedInterface {
    fn get_frame(&self) -> i32 {
        ModelInstanceAnimatedInterface::get_frame(self)
    }
    fn get_frame_count(&self) -> i32 {
        ModelInstanceAnimatedInterface::get_frame_count(self)
    }
    fn set_auto_frame_rate(&self, rate: f32) -> i32 {
        ModelInstanceAnimatedInterface::set_auto_frame_rate(self, rate)
    }
    fn do_auto_frame_update(&self, dt: f32) -> i32 {
        ModelInstanceAnimatedInterface::do_auto_frame_update(self, dt)
    }
}

/// What the one-shot's Init and `DoAnimationTick` ask of `this` (virtual slots and members), in the
/// original's call order. The blanket impl over `PedestrianOneShotClass` is the game's; the
/// tests answer with a fake.
pub trait OneShotHost {
    /// The model type of the model instances.
    type Model: OneShotModel + ?Sized;
    /// Reports whether the occupant part has been initialised.
    fn is_initialized(&self) -> bool;
    /// Recalculates the path offset.
    fn recalculate_path_offset(&self);
    /// Initialises the traffic-automaton part and returns whether it succeeded.
    fn traffic_init(&self) -> bool;
    /// The model instances (null entries are skipped).
    fn models(&self) -> Vec<Option<Rc<Self::Model>>>;
    /// Reads property 0xea958845 through the property holder. Returns nothing without a holder or
    /// property; else the count and, when it is 2 or more, the first two bytes.
    fn anim_count_property(&self) -> Option<(u32, [u8; 2])>;
    /// Updates the opacity from a float time step.
    fn update_opacity(&self, dt: f32);
    /// Removes the instance, with a flag for immediate removal.
    fn remove(&self, immediate: bool);
    /// The number of plays left.
    fn anim_count(&self) -> u8;
    /// Stores the number of plays left.
    fn put_anim_count(&self, n: u8);
}

impl<T: PedestrianOneShotClass + ?Sized> OneShotHost for T {
    type Model = dyn ModelInstanceAnimatedInterface;
    fn is_initialized(&self) -> bool {
        self.as_occupant().expect("cSC4PedestrianOneShot+0x8 (cSC4Occupant)").is_initialized()
    }
    fn recalculate_path_offset(&self) {
        PedestrianClass::recalculate_path_offset(self);
    }
    fn traffic_init(&self) -> bool {
        TrafficAutomaton::init(self.as_traffic_class())
    }
    fn models(&self) -> Vec<Option<Rc<dyn ModelInstanceAnimatedInterface>>> {
        self.automaton().models.borrow().iter().cloned().map(Some).collect()
    }
    fn anim_count_property(&self) -> Option<(u32, [u8; 2])> {
        let occ = self.as_occupant().expect("cSC4PedestrianOneShot+0x8 (cSC4Occupant)");
        let holder = occ.as_property_holder()?;
        let prop = holder.get_property(PROP_ONE_SHOT_ANIM_COUNT)?;
        let v = prop.get_property_value();
        let p = v.uint8_values();
        let n = v.get_count();
        if n < 2 {
            return Some((n, [0, 0]));
        }
        let b0 = p.first().copied().unwrap_or_default();
        let b1 = p.get(1).copied().unwrap_or_default();
        Some((n, [b0, b1]))
    }
    fn update_opacity(&self, dt: f32) {
        AutomatonClass::update_opacity(self, dt);
    }
    fn remove(&self, immediate: bool) {
        AutomatonInterface::remove(self, immediate);
    }
    fn anim_count(&self) -> u8 {
        self.one_shot().anim_count()
    }
    fn put_anim_count(&self, n: u8) {
        self.one_shot().put_anim_count(n);
    }
}

impl PedestrianOneShot {
    /// Builds a one-shot pedestrian from the manager and key by first running the pedestrian constructor (the base part is built first), then installing the vtables and setting the anim count to 5.
    pub fn new(base: Pedestrian) -> Self {
        Self { base, st: RefCell::new(PedestrianOneShotState::default()) }
    }

    /// Returns the class id 0xaa09dc28.
    pub fn get_gz_clsid(&self) -> u32 {
        CLSID_PEDESTRIAN_ONE_SHOT
    }

    /// Returns the animation play count.
    pub fn get_anim_count(&self) -> u8 {
        self.anim_count()
    }

    /// Sets the animation play count.
    pub fn set_anim_count(&self, n: u8) {
        self.put_anim_count(n);
    }

    /// Returns this object for the pedestrian class id 0x896e75af (as the pedestrian's Rc) and for the one-shot class id 0xaa09dc28, adding a reference. Any other id goes to the traffic automaton's query.
    pub fn query_face(this: &dyn PedestrianOneShotClass, iid: u32) -> Option<framework::DynObj> {
        match iid {
            CLSID_PEDESTRIAN => this.me_pedestrian().map(|o| framework::answer!(dyn PedestrianClass, o)),
            CLSID_PEDESTRIAN_ONE_SHOT => this.me_one_shot().map(|o| framework::answer!(dyn PedestrianOneShotClass, o)),
            _ => traffic_query_face(this.as_pedestrian_class(), iid),
        }
    }

    /// Initialises the one-shot pedestrian; see [`Self::init_with`].
    pub fn init(this: &dyn PedestrianOneShotClass) -> bool {
        Self::init_with(this)
    }

    /// An uninitialised occupant first has its path offset recalculated. Then the traffic automaton's
    /// init runs, and its false result is the answer.
    /// Every model gets auto frame rate 0.01.
    /// The play range comes from two tuning bytes, or from the first two bytes of the automaton's
    /// property 0xea958845 when it has 2 or more. The anim count is lo + a uniform random value in
    /// [0, hi + 1 - lo) (u32 arithmetic), low byte.
    pub fn init_with<H: OneShotHost + ?Sized>(h: &H) -> bool {
        if !h.is_initialized() {
            h.recalculate_path_offset();
        }
        let r = h.traffic_init();
        if !r {
            return r;
        }
        for m in h.models().iter().flatten() {
            m.set_auto_frame_rate(ONE_SHOT_FRAME_RATE);
        }
        let (mut lo, mut hi) = with_tuning_params(|t| (t.bytes_1c0[0], t.bytes_1c0[1]));
        if let Some((n, b)) = h.anim_count_property()
            && n >= 2
        {
            lo = b[0];
            hi = b[1];
        }
        let range = (u32::from(hi) + 1).wrapping_sub(u32::from(lo));
        let v = with_s_random(|rng| rng.random_uint32_uniform(range));
        h.put_anim_count(v.wrapping_add(u32::from(lo)).trunc::<u8>());
        r
    }

    /// Advances the animation; see [`Self::do_animation_tick_with`].
    pub fn do_animation_tick(this: &dyn PedestrianOneShotClass, ticks: u32, dt: f32) -> bool {
        Self::do_animation_tick_with(this, ticks, dt)
    }

    /// Updates opacity by dt, and advances every model by dt.
    /// Only the first model is checked: when its frame reaches the frame count - 1 (signed comparison), one play is used up. If none were left, or none remain after this one (the count is decremented), removes the pedestrian (with flag false) and returns false. Otherwise returns true.
    pub fn do_animation_tick_with<H: OneShotHost + ?Sized>(h: &H, _ticks: u32, dt: f32) -> bool {
        h.update_opacity(dt);
        let mut result = true;
        let mut check = true;
        for m in h.models().iter().flatten() {
            m.do_auto_frame_update(dt);
            if !check {
                continue;
            }
            check = false;
            let frame = m.get_frame();
            let count = m.get_frame_count();
            if frame < count.wrapping_sub(1) {
                continue;
            }
            let n = h.anim_count();
            if n != 0 {
                h.put_anim_count(n - 1);
                if n - 1 != 0 {
                    continue;
                }
            }
            h.remove(false);
            result = false;
        }
        result
    }
}

#[cfg(test)]
mod tests_manager;

#[cfg(test)]
mod tests_geometry;

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::automata::Automaton;
    use av_iface::PersistResourceKey;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<PedestrianState>();
        ok::<PedestrianOneShotState>();
        ok::<PedestrianManagerState>();
    };

    /// Builds the pedestrian record directly, without the constructor's random draw.
    fn fresh() -> Pedestrian {
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        Pedestrian {
            base: TrafficAutomaton::new(Automaton::new(None, key)),
            st: RefCell::new(PedestrianState::default()),
        }
    }

    #[test]
    fn default_state_matches_constructor() {
        let p = fresh();
        assert_eq!(p.crowd_reaction(), 0);
        assert_eq!(p.pushed(), 0);
        assert_eq!(p.push_vector(), Vector3 { x: 0.0, y: 0.0, z: 0.0 });
        assert_eq!(p.collision_timer(), 0.0);
        assert_eq!(p.anim_frame_rate(), f32::from_bits(0x3c23_d70a));
        assert_eq!(PedestrianOneShotState::default().anim_count, 5);
        assert_eq!(PedestrianManagerState::default().automaton_clsid, CLSID_PEDESTRIAN);
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let p = fresh();
        p.put_collision_timer(1.5);
        p.put_collision_timer(p.collision_timer() + 2.0);
        assert_eq!(p.collision_timer(), 3.5);
        p.put_pushed(1);
        p.put_crowd_reaction(i32::from(p.pushed()) + 1);
        assert_eq!(p.crowd_reaction(), 2);
        let v = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        p.put_push_vector(v);
        assert_eq!(p.push_vector(), v);
        p.put_anim_frame_rate(0.5);
        assert_eq!(p.anim_frame_rate(), 0.5);
        let one_shot = PedestrianOneShot { base: p, st: RefCell::new(PedestrianOneShotState::default()) };
        assert_eq!(one_shot.anim_count(), 5);
        one_shot.put_anim_count(one_shot.anim_count() - 1);
        assert_eq!(one_shot.anim_count(), 4);
    }
}

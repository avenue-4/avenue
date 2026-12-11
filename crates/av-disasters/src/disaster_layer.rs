//! Shared base of the disaster managers. The derived managers embed [`DisasterManager`] and forward the `DisasterManagerInterface` slots to it; `GetID`, `AttemptDisasterStart` and `OnStandardMessage` (pure here) are theirs.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::DisasterInstance;
use framework::message2::MessageRef;

/// Answers the `MessageTarget2Interface` interface, returning the sub-object at offset 0x18.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Answers the base `Object` interface.
pub const IID_IGZUNKNOWN: u32 = 1;

type Instance = Rc<dyn DisasterInstance>;

fn same(a: &Instance, b: &Instance) -> bool {
    Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
}

/// Plain-data flags of [`DisasterManager`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ManagerBaseState {
    /// Set by `init`, cleared by `shutdown`.
    pub initialized: bool,
    /// While set, adds and removes wait in the pending lists.
    pub processing: bool,
}

/// DisasterManager (sizeof 0x78). The `std::lists` are `Vec`s in list order (`push_back`,
/// erase in place).
#[derive(Default)]
pub struct DisasterManager {
    // The reference count is not stored: AddRef and Release do nothing beyond the base implementation, and the derived classes' `com_class!` use the Object defaults.
    /// The plain-data flags (`initialized`, `processing`).
    st: RefCell<ManagerBaseState>,
    /// A list of disaster instances (each one has a reference taken on it).
    pub instances: RefCell<Vec<Instance>>,
    /// Adds waiting to be applied. Unlike the original game, no reference is taken on these.
    pub pending_add: RefCell<Vec<Instance>>,
    /// Removes waiting to be applied.
    pub pending_remove: RefCell<Vec<Instance>>,
}

impl DisasterManager {
    /// Starts uninitialized, with the flag clear and all three lists empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `init` ran and `shutdown` has not.
    pub fn is_initialized(&self) -> bool {
        self.st.borrow().initialized
    }

    /// Sets the initialized flag.
    pub fn set_initialized(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }

    /// Whether adds and removes are currently deferred.
    pub fn is_processing(&self) -> bool {
        self.st.borrow().processing
    }

    /// Shuts down if initialized, then clears the pending-removal, pending-add and instance lists, in that order.
    pub fn drop_d2(&self) {
        if self.is_initialized() {
            self.shutdown();
        }
        let a = std::mem::take(&mut *self.pending_remove.borrow_mut());
        drop(a);
        let b = std::mem::take(&mut *self.pending_add.borrow_mut());
        drop(b);
        let c = std::mem::take(&mut *self.instances.borrow_mut());
        drop(c);
    }

    pub fn init(&self) -> bool {
        self.set_initialized(true);
        true
    }

    /// Returns true without effect when not initialized. Otherwise it sets the processing flag, shuts down and releases each instance front to back, clears the instance list, clears the processing flag, applies the pending add and remove lists, and marks the manager uninitialized.
    pub fn shutdown(&self) -> bool {
        if !self.is_initialized() {
            return true;
        }
        self.st.borrow_mut().processing = true;
        let list = self.instances.borrow().clone();
        for inst in &list {
            inst.shutdown();
            // Releases the list's reference on each instance, after it is shut down.
            framework::refcount::release(&**inst); // Drops the reference the list holds on each instance.
        }
        drop(list);
        let old = std::mem::take(&mut *self.instances.borrow_mut());
        drop(old);
        self.st.borrow_mut().processing = false;
        self.process_temp_add_remove_lists();
        self.set_initialized(false);
        true
    }

    /// While processing, the instance is queued on the pending-add list. Otherwise, if it is not already in the instance list, it is appended and gains a reference. A null instance panics.
    pub fn add_instance_to_list(&self, inst: Option<&Instance>) {
        let inst = inst.expect("cSC4DisasterManager::AddInstanceToList: null instance");
        if self.is_processing() {
            self.pending_add.borrow_mut().push(inst.clone());
            return;
        }
        if self.instances.borrow().iter().any(|i| same(i, inst)) {
            return;
        }
        self.instances.borrow_mut().push(inst.clone());
        // The list holds one reference count on the instance.
        framework::refcount::add_ref(&**inst); // Adds the reference the list holds on the instance.
    }

    /// While processing, the instance is queued on the pending-remove list and true is returned. Otherwise the first matching entry is erased and released (true), or false is returned if it is absent.
    pub fn remove_instance_from_list(&self, inst: Option<&Instance>) -> bool {
        let inst = inst.expect("cSC4DisasterManager::RemoveInstanceFromList: null instance");
        if self.is_processing() {
            self.pending_remove.borrow_mut().push(inst.clone());
            return true;
        }
        let pos = self.instances.borrow().iter().position(|i| same(i, inst));
        let Some(pos) = pos else { return false };
        let removed = self.instances.borrow_mut().remove(pos);
        // Releases the list's reference once the node is removed; if it was the last reference, the instance is destroyed.
        framework::refcount::release(&*removed); // Releases the list's reference.
        drop(removed);
        true
    }

    /// Counts the instances whose `GetPhase` returns 1.
    pub fn get_active_instance_count(&self) -> i32 {
        let list = self.instances.borrow().clone();
        let mut n = 0i32;
        for i in &list {
            n += i32::from(i.get_phase() == 1);
        }
        n
    }

    /// Returns the instance list.
    pub fn get_instances(&self) -> Vec<Instance> {
        self.instances.borrow().clone()
    }

    /// Adds each pending instance via `AddInstanceToList` and clears the pending-add list; removes each pending instance via `RemoveInstanceFromList` and clears the pending-remove list.
    pub fn process_temp_add_remove_lists(&self) {
        let adds = self.pending_add.borrow().clone();
        for i in &adds {
            self.add_instance_to_list(Some(i));
        }
        self.pending_add.borrow_mut().clear();
        let removes = self.pending_remove.borrow().clone();
        for i in &removes {
            self.remove_instance_from_list(Some(i));
        }
        self.pending_remove.borrow_mut().clear();
    }

    /// Queries for the `Message2StandardInterface` interface (every message2 in this crate implements it) and, if found, passes the message to the supplied handler, which the derived class provides.
    pub fn do_message(&self, msg: &MessageRef, on_standard_message: impl FnOnce(&MessageRef) -> bool) -> bool {
        on_standard_message(msg)
    }
}

use std::collections::BTreeMap;
use std::rc::Weak;

use av_api::prelude::ctx;
use av_iface::CameraControlInterface;
use av_iface::msg::{self, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_iface::{
    DisasterLayer_DisasterCost, DisasterLayerInterface, DisasterLayerSpecialBldgInfo, DisasterManagerInterface,
    EngineString, Object, OccupantInterface, Vector3,
};
use framework::message2::{MessageServer2Interface, MessageTarget2Interface as Target2, TargetRef};

/// Damage cost charged per network tile: 10.
pub static K_DAMAGE_COST_PER_NETWORK_TILE: i64 = 10;

/// Seven {manager id, class ID} pairs listing the disaster managers.
pub const INIT_DLIST: [(u32, u32); 7] = [
    (0xc4c90997, 0xa9b5ab9f),
    (0x621cda33, 0x69c1718e),
    (0x42963812, 0x0a086bd3),
    (0x4a1332e8, 0x4a132fdf),
    (0xca380b06, 0x4a38206c),
    (0x6a7b4397, 0x6a7b3e9b),
    (0xebfb0404, 0xebfb0402),
];

/// The five message types damage assessment subscribes to on start and unsubscribes from on end, in order: -1712385725, -381259284, -381259285, -1991872010, -381259283.
pub const DAMAGE_SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::OccupantRemoved,
    msg::DispatchState5,
    msg::DispatchBegun,
    msg::DispatchEnded,
    msg::DispatchDeactivated,
];
/// Property read when an occupant is removed (id 2317106802).
pub const PROP_DAMAGE_COST: u32 = 2317106802;
/// Occupant type value identifying a building: 0x278128a0.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
/// Occupant type value identifying a network tile: 0xc772bf98.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772bf98;

/// The clock of [`LayerTimer`]: the platform's SDL tick count in milliseconds (virtual under the test kernel).
/// Not `sound::clock::now_ms`: that clock drops the host stalls the sound pump skips (`sound::clock::skip_stall`), so a timer on it went back in time after every stall. The fire's update waits for `elapsed >= next update`; with the elapsed time thrown back below it, no fire was ever updated again. The fire a meteor or torch lit never burned out, and the layer stayed emergency-paused.
fn ticks_ms() -> u32 {
    framework::clock::sdl_get_ticks()
}

/// A timer read from `SDL_GetTicks` ([`ticks_ms`]),
/// with the units the dispatch timers use.
#[derive(Clone, Copy, Debug)]
pub struct LayerTimer {
    pub units: u32,
    start: Option<u32>,
    accumulated: u64,
}

impl LayerTimer {
    /// Creates a stopped, zeroed timer for the given units.
    pub fn new(units: u32) -> Self {
        Self { units, start: None, accumulated: 0 }
    }
    pub fn set_units(&mut self, u: u32) {
        self.units = u;
    }
    /// Zeroes both the accumulated time and the start time.
    pub fn reset(&mut self) {
        self.start = None;
        self.accumulated = 0;
    }
    pub fn is_running(&self) -> bool {
        self.start.is_some()
    }
    /// Starts the timer: the start time becomes now, dropping any interval already running.
    pub fn start(&mut self) {
        self.start = Some(ticks_ms());
    }
    /// When running, adds the time since start to the accumulated total.
    pub fn stop(&mut self) {
        if let Some(s) = self.start.take() {
            self.accumulated = self.accumulated.wrapping_add(u64::from(ticks_ms().wrapping_sub(s)));
        }
    }
    /// The accumulated milliseconds plus the running interval (`SDL_GetTicks` wraps as a u32).
    fn ms(&self) -> u64 {
        let run = self.start.map_or(0, |s| u64::from(ticks_ms().wrapping_sub(s)));
        self.accumulated.wrapping_add(run)
    }
    /// Elapsed milliseconds, truncated to 32 bits. Unit 3 multiplies by 1000, unit 4 is taken as is, and other units give 0.
    pub fn elapsed(&self) -> u32 {
        let v = self.ms().trunc::<u32>();
        match self.units {
            3 => v.wrapping_mul(1000),
            4 => v,
            _ => 0,
        }
    }
    /// Elapsed time as `f32`, by unit: 3 multiplies the milliseconds by 1000.0, 4 converts them as is, 5 divides by 1000.0, 6 divides by 60000.0, and other units give 0.
    pub fn elapsed_f32(&self) -> f32 {
        let ms = self.ms();
        match self.units {
            3 => ms.to_f32_lossy() * 1000.0f32,
            4 => ms.to_f64_lossy().to_f32_lossy(),
            5 => ms.to_f32_lossy() / 1000.0f32,
            6 => ms.to_f32_lossy() / 60000.0f32,
            _ => 0.0,
        }
    }
}

/// Disaster location record, 32 bytes, stored in a vector on the layer.
#[derive(Clone)]
pub struct DisasterLocation {
    /// Not reference-counted.
    pub instance: Option<Instance>,
    /// The position of the cell on the grid.
    pub x: i32,
    pub z: i32,
    /// The zoom that `GoToNextDisaster` asks for.
    pub zoom: i32,
    /// A reference to the occupant is taken by `RegisterDisasterLocation` and released when the
    /// location is unregistered.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
}

/// Reads one byte of the preferences record. An empty slot reads 0 rather than faulting, a safe exit. The layer does not automatically call `GoToNextDisaster` from `RegisterDisasterLocation`.
fn pref_byte(off: usize) -> u8 {
    let Some(p) = ctx().try_preferences() else { return 0 };
    p.u8_at(off)
}

/// Returns the animation tick manager system service, or None when it is absent. Every disaster's init and shutdown adds its tick target to it.
pub(crate) fn sl_atm() -> Option<Rc<dyn av_iface::AnimationTickManagerInterface>> {
    ::av_api::services::ctx().try_animation_tick_manager()
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The removed occupant. It travels in the message's `Object` slot (the catalog's
/// `OccupantRemoved` carries no payload yet; the transitional reader takes either form) and is
/// requested as an occupant.
fn msg_occupant(msg: &framework::message2::MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

use av_iface::get_property_value as get_property_i64;
use framework::cast::*;

/// Prints `what` on stderr once per process: the safe exits below are divergences that must not
/// pass in silence (review of R-O0-02).
fn warn_once(already_warned: &std::sync::atomic::AtomicBool, what: &str) {
    if !already_warned.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("av-disasters: {what}");
    }
}
static WARN_PROFILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Returns the building profile's flags. The profile type here does not carry the flags field
/// yet, so this returns 0.
/// Unlike the original game, a removed building still counts in the running tally and the total
/// cost, but not in the per-flag pairs or the special-building list (`flags & 0x1800400`). Warned
/// once on stderr.
fn building_profile_flags(_p: &av_iface::BuildingProfile) -> u32 {
    warn_once(&WARN_PROFILE, "BuildingProfile+0x2c missing in av-iface: DoOnOccupantRemoval uses flags 0");
    0
}

/// Returns the camera's current zoom, read directly from the camera control.
fn camera_zoom(c: &dyn CameraControlInterface) -> i32 {
    c.get_zoom()
}

fn new_disaster_cost() -> DisasterLayer_DisasterCost {
    DisasterLayer_DisasterCost {
        count: 0,
        cost: 0,
        count_flag1: 0,
        cost_flag1: 0,
        count_flag2: 0,
        cost_flag2: 0,
        count_flag4: 0,
        cost_flag4: 0,
        count_flag20: 0,
        cost_flag20: 0,
        special_buildings: Vec::new(),
        fire_dispatch_effectiveness: 0.0,
        police_dispatch_effectiveness: 0.0,
    }
}

fn same_ptr<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        _ => false,
    }
}

pub struct DisasterLayer {
    /// Self handle: `target` hand out `this` from `&self` methods no `Rc` reaches.
    me: Weak<DisasterLayer>,
    // The reference count of the base object is not kept, since releasing it has no side effect.
    /// The plain-data part of the layer (timers, counters, cost block).
    st: RefCell<LayerState>,
    /// A map from u32 to disaster managers.
    pub managers: RefCell<BTreeMap<u32, Rc<dyn DisasterManagerInterface>>>,
    /// A list of disaster locations.
    pub locations: RefCell<Vec<DisasterLocation>>,
}

/// Plain-data state of [`DisasterLayer`]; `Send + Sync`, so it never holds a handle.
pub struct LayerState {
    /// Dispatch timers for `GetData1` in {1, 5} (fire side of ending dispatch timers), keyed by `GetData2`.
    pub fire_timers: BTreeMap<u32, LayerTimer>,
    /// The same for `GetData1` in {0, 6} (police side).
    pub police_timers: BTreeMap<u32, LayerTimer>,
    /// A timer (units 4 at construction).
    pub total_timer: LayerTimer,
    /// Disable counter (`EnableDisasters`).
    pub disabled: i32,
    pub initialized: bool,
    /// Disasters currently ongoing.
    pub ongoing: i32,
    /// The cost block, the special buildings and the two effectiveness floats.
    pub cost: DisasterLayer_DisasterCost,
    /// Index of the location `GoToNextDisaster` visits next.
    pub location_cursor: i32,
}

impl Default for LayerState {
    fn default() -> Self {
        Self {
            fire_timers: BTreeMap::new(),
            police_timers: BTreeMap::new(),
            total_timer: LayerTimer::new(4),
            disabled: 0,
            initialized: false,
            ongoing: 0,
            cost: new_disaster_cost(),
            location_cursor: 0,
        }
    }
}

impl DisasterLayer {
    /// Creates an empty layer: both maps are empty, the dispatch timer is set up with a 4-unit timer, the three counters start at zero, the vectors are empty, and the trailing fields are zeroed.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(LayerState::default()),
            managers: RefCell::new(BTreeMap::new()),
            locations: RefCell::new(Vec::new()),
        })
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Stops the total timer and every dispatch timer, then sums their seconds in key order using single precision.
    /// When both protection simulators are present, stores sum / (count * total) as the fire and police values, or 0 when there were no dispatches.
    pub fn end_dispatch_timers(&self) {
        let (total, fire, police) = {
            let mut st = self.st.borrow_mut();
            st.total_timer.stop();
            let total = st.total_timer.elapsed_f32();
            let mut fire = 0.0f32;
            for t in st.fire_timers.values_mut() {
                t.stop();
                fire += t.elapsed_f32();
            }
            let mut police = 0.0f32;
            for t in st.police_timers.values_mut() {
                t.stop();
                police += t.elapsed_f32();
            }
            (total, fire, police)
        };
        let (Some(fs), Some(ps)) = (ctx().try_fire_protection_sim(), ctx().try_police_sim()) else { return };
        let nf = fs.get_total_dispatch_count().cast_unsigned();
        let np = ps.get_total_dispatch_count().cast_unsigned();
        let mut st = self.st.borrow_mut();
        st.cost.fire_dispatch_effectiveness = if nf == 0 { 0.0 } else { fire / (nf.to_f32_lossy() * total) };
        st.cost.police_dispatch_effectiveness = if np == 0 { 0.0 } else { police / (np.to_f32_lossy() * total) };
    }

    /// Removes the five damage-assessment notifications, then ends the dispatch timers.
    pub fn end_damage_assessment(&self) {
        if let Some(ms2) = sl_ms2()
            && let Some(t) = self.target()
        {
            DAMAGE_SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        self.end_dispatch_timers();
    }

    /// Deletes and clears both timer maps, then resets the total timer.
    pub fn clear_dispatch_timers(&self) {
        let mut st = self.st.borrow_mut();
        st.fire_timers.clear();
        st.police_timers.clear();
        st.total_timer.reset();
    }

    pub fn start_dispatch_timers(&self) {
        self.clear_dispatch_timers();
        let mut st = self.st.borrow_mut();
        let t = &mut st.total_timer;
        t.set_units(5);
        t.reset();
        t.start();
    }

    /// Zeroes the ten disaster cost counters and totals and clears the special buildings list. The fire and police values are left untouched.
    pub fn reset_disaster_cost(&self) {
        let mut st = self.st.borrow_mut();
        let c = &mut st.cost;
        c.count = 0;
        c.cost = 0;
        c.count_flag1 = 0;
        c.cost_flag1 = 0;
        c.count_flag2 = 0;
        c.cost_flag2 = 0;
        c.count_flag4 = 0;
        c.cost_flag4 = 0;
        c.count_flag20 = 0;
        c.cost_flag20 = 0;
        let v = std::mem::take(&mut c.special_buildings);
        drop(st);
        drop(v);
    }

    /// Adds the five damage-assessment notifications, resets the disaster cost, and starts the dispatch timers.
    pub fn start_damage_assessment(&self) {
        if let Some(ms2) = sl_ms2()
            && let Some(t) = self.target()
        {
            DAMAGE_SUBSCRIPTIONS.add(&*ms2, &t);
        }
        self.reset_disaster_cost();
        self.start_dispatch_timers();
    }

    /// Does nothing without the message service. Otherwise creates a message, sets its type and its three data fields, posts it, and releases it.
    /// In the typed variant, the three data fields are the three arguments.
    pub fn post_message<M: msg::MessageId<Data = M>>(m: &M) {
        let Some(ms2) = sl_ms2() else { return };
        ms2.post(m, false);
    }

    /// Only acts in an established city. Adds the occupant's damage cost (the i64 property 0x8a1c3e72) to the total.
    /// A building also counts toward the building total and toward the pairs selected by its profile flags (bits 1, 2, 4 and 0x20). Flags 0x1800400 record a special-building entry {name, 0, cost}.
    /// A network tile without the property costs the per-network-tile damage constant.
    pub fn do_on_occupant_removal(&self, msg: &framework::message2::MessageRef) {
        let city = ctx().city();
        if !city.get_established() {
            return;
        }
        let occ = msg_occupant(msg).expect("cSC4DisasterLayer::DoOnOccupantRemoval: GetVoid1");
        let holder = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
        let mut cost: i64 = 0;
        let ty = occ.get_type();
        let found = get_property_i64(&*holder, PROP_DAMAGE_COST, &mut cost);
        if ty == OCCUPANT_TYPE_BUILDING {
            if let Some(b) = occ.as_building_occupant() {
                let profile = b.get_building_profile();
                self.st.borrow_mut().cost.count += 1;
                let flags = building_profile_flags(&profile);
                {
                    let mut st = self.st.borrow_mut();
                    let c = &mut st.cost;
                    if flags & 1 != 0 {
                        c.cost_flag1 = c.cost_flag1.wrapping_add(cost);
                        c.count_flag1 += 1;
                    }
                    if flags & 2 != 0 {
                        c.cost_flag2 = c.cost_flag2.wrapping_add(cost);
                        c.count_flag2 += 1;
                    }
                    if flags & 4 != 0 {
                        c.cost_flag4 = c.cost_flag4.wrapping_add(cost);
                        c.count_flag4 += 1;
                    }
                    if flags & 0x20 != 0 {
                        c.cost_flag20 = c.cost_flag20.wrapping_add(cost);
                        c.count_flag20 += 1;
                    }
                }
                if flags & 0x1800400 != 0 {
                    let name = b.get_building_name();
                    let info = DisasterLayerSpecialBldgInfo {
                        name: EngineString::from_str(name.as_str()),
                        reserved_20: 0,
                        cost,
                    };
                    self.st.borrow_mut().cost.special_buildings.push(info);
                }
            }
        } else if ty == OCCUPANT_TYPE_NETWORK && !found {
            cost = K_DAMAGE_COST_PER_NETWORK_TILE;
        }
        let mut st = self.st.borrow_mut();
        st.cost.cost = st.cost.cost.wrapping_add(cost);
    }

    /// Data1 values 1 and 5 pick the first timer map, 0 and 6 pick the second, and anything else does nothing.
    /// The timer for key data2 is created (units 4, then 5) if it is absent, before the message type is checked.
    /// Message 0xe94671ec starts the timer when it is stopped. Messages 0xe94671eb, 0xe94671ed and 0x894671f6 stop it when it is running.
    pub fn do_dispatch_message(&self, msg: &framework::message2::MessageRef) {
        let kind = msg.get_data(1).trunc::<i32>();
        let key = msg.get_data(2).trunc::<u32>();
        let mut st = self.st.borrow_mut();
        let m = if (kind | 4) == 5 {
            &mut st.fire_timers
        } else if kind == 0 || kind == 6 {
            &mut st.police_timers
        } else {
            return;
        };
        let t = m.entry(key).or_insert_with(|| {
            let mut t = LayerTimer::new(4);
            t.set_units(5);
            t
        });
        // Signed decimal forms of the same IDs: -1991872010, -381259285 and -381259283 stop a running timer, and -381259284 starts a stopped one.
        let stop = match_msg!(msg {
            msg::DispatchEnded(_) | msg::DispatchBegun(_) | msg::DispatchDeactivated(_) => true,
            msg::DispatchState5(_) => {
                if !t.is_running() {
                    t.start();
                }
                false
            }
            _ => false,
        });
        if stop && t.is_running() {
            t.stop();
        }
    }

    /// If the occupant is still in the occupant manager, uses its position converted to a cell. If the occupant is gone, the cell is left as it is.
    /// Without an occupant, uses the instance's location when that lookup succeeds.
    pub fn resolve_disaster_location(&self, loc: &mut DisasterLocation) {
        if let Some(occ) = loc.occupant.clone() {
            let om = ctx().occupant_manager();
            if !om.find_occupant(Some(&occ), false, None, None) {
                return;
            }
            let mut p = [0.0f32; 3];
            occ.get_position(&mut p);
            let (mut x, mut z) = (0, 0);
            ctx().city().position_to_cell(p[0], p[2], &mut x, &mut z);
            loc.x = x;
            loc.z = z;
        } else {
            let inst = loc.instance.clone().expect("tDisasterLocation without instance");
            let (mut x, mut z) = (0, 0);
            if !inst.get_location(&mut x, &mut z) {
                return;
            }
            loc.x = x;
            loc.z = z;
        }
    }

    fn resolve_at(&self, idx: usize) -> DisasterLocation {
        let mut loc = self.locations.borrow()[idx].clone();
        self.resolve_disaster_location(&mut loc);
        if let Some(slot) = self.locations.borrow_mut().get_mut(idx) {
            slot.x = loc.x;
            slot.z = loc.z;
        }
        loc
    }

    /// Clamps the cursor to the last entry and resolves it. Returns x, z and zoom, then moves the cursor back one entry, wrapping to the end.
    pub fn get_next_disaster_location(&self, a: Option<&mut i32>, b: Option<&mut i32>, c: Option<&mut i32>) -> bool {
        let n = self.locations.borrow().len().trunc::<i32>();
        if n == 0 {
            return false;
        }
        let cursor = {
            let mut st = self.st.borrow_mut();
            if st.location_cursor >= n {
                st.location_cursor = n - 1;
            }
            st.location_cursor
        };
        let loc = self.resolve_at(cursor.wrap::<usize>());
        if let Some(a) = a {
            *a = loc.x;
        }
        if let Some(b) = b {
            *b = loc.z;
        }
        if let Some(c) = c {
            *c = loc.zoom;
        }
        let mut st = self.st.borrow_mut();
        let v = st.location_cursor;
        st.location_cursor = (if v > 0 { v } else { n }) - 1;
        true
    }
}

impl Drop for DisasterLayer {
    /// Shuts down if the layer was initialized. The members clean up after themselves.
    fn drop(&mut self) {
        if self.st.borrow().initialized {
            DisasterLayerInterface::shutdown(self);
        }
    }
}

impl Object for DisasterLayer {
    // Interface lookup: ID 0x452294aa returns the message-target face and 0x29b02a2c returns the second face. Any other ID falls back to the base unknown's lookup.
    // Add-ref and release use the base defaults with no side effects.
    framework::interfaces! { DisasterLayer {
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterLayerInterface,
        dyn Object,
    } }
}

impl Target2 for DisasterLayer {
    /// Routes messages: data1 values 0xe94671eb to 0xe94671ed and 0x894671f6 go to [`do_dispatch_message`]. 0x99ef1143 goes to [`do_on_occupant_removal`]. Checks run in that order, and the function always returns true.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        match_msg!(msg {
            msg::DispatchBegun(_) | msg::DispatchState5(_) | msg::DispatchDeactivated(_) | msg::DispatchEnded(_) => {
                self.do_dispatch_message(msg);
            }
            msg::OccupantRemoved(_) => self.do_on_occupant_removal(msg),
            _ => {}
        });
        true
    }
    /// The message-target face is a unknown whose lookup is this layer's own, so a target can reach the other faces.
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn Object>)
    }
}

impl DisasterLayerInterface for DisasterLayer {
    /// Initializes once. Resets the counter to zero, then for each entry in the disaster list, initializes the manager already stored there or looks up its class object, stores it under its ID (holding a reference), and initializes it.
    /// Then resets the disaster cost.
    fn init(&self) -> bool {
        {
            let mut st = self.st.borrow_mut();
            if st.initialized {
                return true;
            }
            st.initialized = true;
            st.disabled = 0;
        }
        for (id, clsid) in INIT_DLIST {
            if let Some(m) = self.get_disaster_manager(id) {
                m.init();
            } else if let Some(m) = ctx().create::<dyn DisasterManagerInterface>(clsid) {
                // Looks up the class object for the disaster-manager interface ID 0x21e9cbf.
                let key = m.get_id().cast_unsigned();
                self.managers.borrow_mut().insert(key, m.clone());
                m.init();
            }
        }
        self.reset_disaster_cost();
        true
    }

    /// Shuts down once. Ends damage assessment, then shuts down and releases each manager in key order, and clears the map.
    fn shutdown(&self) -> bool {
        {
            let mut st = self.st.borrow_mut();
            if !st.initialized {
                return true;
            }
            st.initialized = false;
        }
        self.end_damage_assessment();
        let list: Vec<_> = self.managers.borrow().values().cloned().collect();
        for m in &list {
            m.shutdown();
        }
        drop(list);
        let old = std::mem::take(&mut *self.managers.borrow_mut());
        drop(old);
        true
    }

    /// The counter goes down by one when enabling and up by one when disabling, floored at zero.
    /// The increment wraps on overflow: 0x80000000 - 1 gives 0x7fffffff, and no floor is applied. This was found by fuzzing and is kept as it is.
    fn enable_disasters(&self, disasters: bool) -> bool {
        {
            let mut st = self.st.borrow_mut();
            let v = st.disabled.wrapping_add(if disasters { -1 } else { 1 });
            st.disabled = if v < 0 { 0 } else { v };
        }
        self.disasters_enabled()
    }

    fn disasters_enabled(&self) -> bool {
        self.st.borrow().disabled == 0
    }

    /// Looks up the disaster manager for the given ID in the map.
    fn get_disaster_manager(&self, manager_id: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.managers.borrow().get(&manager_id).cloned()
    }

    /// On the first disaster, pauses the emergency system, starts damage assessment, and disables saving.
    /// Then gets the most recent disaster location and posts a message carrying {0xca1b1e64, count, x, z, the instance ID, the instance}.
    fn disaster_has_begun(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>) {
        let prev_ongoing = {
            let mut st = self.st.borrow_mut();
            let prev = st.ongoing;
            st.ongoing = prev.wrapping_add(1);
            prev
        };
        if prev_ongoing == 0 {
            if let Some(s) = ctx().try_simulator() {
                s.emergency_pause();
            }
            self.start_damage_assessment();
            if let Some(c) = ctx().try_city() {
                c.disable_save();
            }
        }
        let (mut x, mut z) = (0i32, 0i32);
        self.get_most_recent_disaster_location(disaster_instance, Some(&mut x), Some(&mut z));
        let Some(ms2) = sl_ms2() else { return };
        let inst = disaster_instance.expect("cSC4DisasterLayer::DisasterHasBegun: null instance").clone();
        // SetType(0xca1b1e64), SetData1..4, SetVoid1(instance) as a Object, MessagePost(msg, 0)
        ms2.post(
            &msg::DisasterBegun {
                ongoing: prev_ongoing.wrapping_add(1),
                x,
                z,
                id: inst.get_id(),
                instance: Some({
                    framework::concrete_slot::publish_role(&inst);
                    inst as Rc<dyn Object>
                }),
            },
            false,
        );
    }

    /// Only acts when initialized with one disaster ongoing. When the last one ends, re-enables saving, resumes the emergency system, ends damage assessment, and posts message 0xaa1b2002 with {0, 0, 0}.
    fn disaster_has_ended(&self) {
        let v = {
            let mut st = self.st.borrow_mut();
            if !st.initialized || st.ongoing == 0 {
                return;
            }
            st.ongoing -= 1;
            st.ongoing
        };
        if v != 0 {
            return;
        }
        if let Some(c) = ctx().try_city() {
            c.enable_save();
        }
        if let Some(s) = ctx().try_simulator() {
            s.emergency_resume();
        }
        self.end_damage_assessment();
        Self::post_message(&msg::DisasterEnded { data1: 0, data2: 0, data3: 0 });
    }

    fn is_a_disaster_ongoing(&self) -> bool {
        self.st.borrow().ongoing != 0
    }

    /// Makes the centre of the next location's cell, at terrain height, the camera target.
    /// If the requested zoom is more than one level above the current zoom and render setting property 37 is set, sets the zoom to the requested level.
    /// Returns true when there was a location.
    fn go_to_next_disaster(&self) -> bool {
        let (mut x, mut z, mut zoom) = (0i32, 0i32, 0i32);
        if !self.get_next_disaster_location(Some(&mut x), Some(&mut z), Some(&mut zoom)) {
            return false;
        }
        let city = ctx().city();
        let (mut px, mut pz) = (0.0f32, 0.0f32);
        city.cell_center_to_position(x, z, &mut px, &mut pz);
        let alt = ctx().terrain().get_altitude(px, pz);
        let pos = Vector3 { x: px, y: alt, z: pz };
        let renderer = ctx().renderer();
        let cam = renderer.get_camera_control();
        if let Some(cam) = cam {
            cam.set_view_target_position(&pos);
            let zf = zoom.to_f32_lossy();
            let cur = camera_zoom(&*cam);
            let cur = cur.to_f32_lossy();
            if zf > -1.0f32 + cur
                && ctx().try_render_properties().is_some_and(|p| p.bool_value(37))
                && (zoom.wrapping_sub(1)).to_f32_lossy() > cur
            {
                cam.set_zoom(zf);
            }
        }
        true
    }

    /// Returns the most recent location: the last entry overall, or the last entry for that instance. It is resolved, and its x and z are returned.
    fn get_most_recent_disaster_location(
        &self,
        disaster_instance: Option<&Rc<dyn DisasterInstance>>,
        out_x: Option<&mut i32>,
        out_z: Option<&mut i32>,
    ) -> bool {
        let n = self.locations.borrow().len().trunc::<i32>();
        if n == 0 {
            return false;
        }
        let mut idx = n;
        if let Some(inst) = disaster_instance {
            let found = self.locations.borrow().iter().rposition(|l| same_ptr(l.instance.as_ref(), Some(inst)));
            match found {
                Some(i) => idx = i.trunc::<i32>() + 1,
                None => return false,
            }
        }
        let loc = self.resolve_at((idx - 1).wrap::<usize>());
        if let Some(a) = out_x {
            *a = loc.x;
        }
        if let Some(b) = out_z {
            *b = loc.z;
        }
        true
    }

    /// Appends the location, taking a reference to the occupant, and moves the cursor to the new last entry.
    /// If the flag is set and the preference is on, goes to the next disaster.
    fn register_disaster_location(
        &self,
        disaster_instance: Option<&Rc<dyn DisasterInstance>>,
        x: i32,
        z: i32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        zoom: i32,
        go_to_next: bool,
    ) -> bool {
        self.locations.borrow_mut().push(DisasterLocation {
            instance: disaster_instance.cloned(),
            x,
            z,
            zoom,
            occupant: occupant.cloned(),
        });
        let last = self.locations.borrow().len().trunc::<i32>() - 1;
        self.st.borrow_mut().location_cursor = last;
        if !go_to_next || pref_byte(0xf08) == 0 {
            return true;
        }
        self.go_to_next_disaster();
        true
    }

    /// Walks from back to front. Every entry for the instance (all entries when none is given) releases its occupant and is removed. Returns true when any entry was removed.
    fn unregister_disaster_locations(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>) -> bool {
        let n = self.locations.borrow().len();
        let mut any = false;
        for i in (0..n).rev() {
            let hit = disaster_instance.is_none()
                || same_ptr(self.locations.borrow()[i].instance.as_ref(), disaster_instance);
            if hit {
                let removed = self.locations.borrow_mut().remove(i);
                drop(removed);
                any = true;
            }
        }
        any
    }

    /// Walks from back to front and removes the entries matching both the instance and the occupant, releasing the occupant.
    fn unregister_disaster_location_by_occupant(
        &self,
        disaster_instance: Option<&Rc<dyn DisasterInstance>>,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let n = self.locations.borrow().len();
        let mut any = false;
        for i in (0..n).rev() {
            let hit = {
                let l = &self.locations.borrow()[i];
                same_ptr(l.instance.as_ref(), disaster_instance) && same_ptr(l.occupant.as_ref(), occupant)
            };
            if hit {
                let removed = self.locations.borrow_mut().remove(i);
                drop(removed);
                any = true;
            }
        }
        any
    }

    fn get_disaster_location_count(&self) -> u64 {
        self.locations.borrow().len() as u64
    }

    /// Returns the location at the index if it is in range and has an instance. The instance is handed out with an added reference, along with x and z.
    fn get_disaster_location_by_index(
        &self,
        index: i32,
        out_disaster_instance: &mut Option<Rc<dyn DisasterInstance>>,
        out_x: Option<&mut i32>,
        out_z: Option<&mut i32>,
    ) -> bool {
        if index < 0 {
            return false;
        }
        let locs = self.locations.borrow();
        if locs.len().trunc::<i32>() <= index {
            return false;
        }
        let l = &locs[index.wrap::<usize>()];
        let Some(inst) = l.instance.clone() else { return false };
        *out_disaster_instance = Some(inst);
        if let Some(a) = out_x {
            *a = l.x;
        }
        if let Some(b) = out_z {
            *b = l.z;
        }
        true
    }

    /// Borrows the disaster cost record.
    fn get_disaster_cost(&self) -> std::cell::Ref<'_, DisasterLayer_DisasterCost> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.cost)
    }
}

/// Checks the dispatch, timer and location functions by comparing this port's printed output with a recorded run, using generated fakes.
/// Occupant removal is not covered yet, because the generated fakes for occupant types do not compile.
#[cfg(test)]
mod tests_layer_timer;
#[cfg(test)]
mod tests_query_interface_and_dispatch;

#[cfg(test)]
mod tests_camera_zoom {
    //! Go to disaster reads the current zoom directly from the camera control to decide whether to zoom in.
    //! Previously `camera_zoom` returned `None`, so the zoom never changed.
    use std::cell::Cell;

    use super::*;

    struct Cam(Cell<i32>);
    impl framework::Object for Cam {}
    impl av_iface::FakeSerializable for Cam {}
    impl av_iface::FakeCameraControlInterface for Cam {
        fn get_zoom(&self) -> i32 {
            self.0.get()
        }
    }

    #[test]
    fn camera_zoom_reads_the_camera_controls_zoom() {
        let cam = Rc::new(Cam(Cell::new(3)));
        let c: Rc<dyn CameraControlInterface> = cam.clone();
        assert_eq!(camera_zoom(&*c), 3);
        // Each call reads the field again (the original reads it at the moment of the jump).
        cam.0.set(5);
        assert_eq!(camera_zoom(&*c), 5);
        cam.0.set(1);
        assert_eq!(camera_zoom(&*c), 1);
    }
}

#[cfg(test)]
mod tests_plain_state {
    //! The plain-data state of the base manager and of the layer is `Send + Sync`, starts at the
    //! documented defaults, and its accessors never hold a borrow across a call.
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn plain_states_are_send_and_sync() {
        assert_send_sync::<ManagerBaseState>();
        assert_send_sync::<LayerState>();
    }

    #[test]
    fn manager_base_defaults_and_round_trip() {
        let m = DisasterManager::new();
        assert!(!m.is_initialized());
        assert!(!m.is_processing());
        assert!(m.init());
        assert!(m.is_initialized());
        m.set_initialized(false);
        assert!(!m.is_initialized());
        assert!(m.get_instances().is_empty());
    }

    #[test]
    fn layer_state_defaults() {
        let st = LayerState::default();
        assert_eq!((st.disabled, st.ongoing, st.location_cursor), (0, 0, 0));
        assert!(!st.initialized);
        assert_eq!(st.total_timer.units, 4);
        assert!(st.fire_timers.is_empty() && st.police_timers.is_empty());
        assert_eq!(st.cost.cost, 0);
    }

    #[test]
    fn layer_accessors_do_not_panic_on_nested_borrows() {
        let layer = DisasterLayer::new();
        assert!(layer.disasters_enabled());
        layer.enable_disasters(false);
        layer.enable_disasters(false);
        assert!(!layer.disasters_enabled());
        layer.enable_disasters(true);
        layer.enable_disasters(true);
        layer.enable_disasters(true);
        assert!(layer.disasters_enabled(), "the counter is floored at zero");
        assert!(!layer.is_a_disaster_ongoing());
        layer.reset_disaster_cost();
        layer.clear_dispatch_timers();
        assert_eq!(layer.get_disaster_cost().cost, 0);
        assert!(!layer.go_to_next_disaster());
    }
}

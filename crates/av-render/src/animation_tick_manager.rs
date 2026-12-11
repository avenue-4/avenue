//! Animation tick manager. On each `DoAnimationTick` it sends the animation-tick message to the targets registered in four priority bands, each band firing in its own phase of an 8-tick cycle.
//! Deliberate differences:
//! - Targets are [`TargetRef`]; cloning and dropping the `Rc` replaces `AddRef` and Release.
//! - The original keeps each band in a pointer-hashed set, so the order in which a band's targets
//!   are ticked (and written to a save) follows their heap addresses. Here each band is a
//!   [`TickBand`] that walks its targets in registration order, so runs of the same city tick them
//!   in the same order. The set of targets with a pending change is still address-hashed
//!   (`MessageTargetPtrHash`) because it is only used for lookups.
//! - Write reaches each target's unknown through `MessageTarget2Interface::as_unknown`; targets without that face are written as a null object.
//! - Read puts the j-th object read for each band into band j. Only j < 4 is kept; any further objects in a band are released rather than written past the end of the bands.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_base::framework::{Service, ServiceRef};
use av_iface::{AnimationTickManagerInterface, IStream, OStream, Object, Serializable};
use av_win::controls::value_support::Timer;
use framework::cast::*;
use framework::libcxx::{Address, ByAddress, LibcxxHash, UnorderedSet};
use framework::message2::{Message2, MessageRef, MessageTarget2Interface, StandardMessage, TargetRef};

/// Answered by the class itself.
pub const IID_ANIMATION_TICK_MANAGER: u32 = 0x86ad10ed;
/// Answered by the serializable subobject.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Answered by the message-target subobject.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;
/// Service ID under which the tick manager is registered, with priority -2000000.
pub const SERVICE_ANIMATION_TICK_MANAGER: u32 = 0x86ad10ec;
pub const SERVICE_PRIORITY: i32 = -2_000_000;
pub const CLSID_ANIMATION_TICK_MANAGER: u32 = 0xa9c73857;
/// Type of the tick message, set during `init`.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Both tick timers count in microseconds.
const TIMER_UNITS_MICROSECONDS: u32 = 3;

/// One priority band: its targets in registration order, with lookup by target.
///
/// Each target is stored once, under the registration number it got when it entered the band;
/// iteration walks those numbers in increasing order, so the tick reaches the targets in the order
/// they were registered, wherever they live in memory. The second index maps a target's address to
/// its number for lookups and removal. Both indexes change together in [`TickBand::insert`] and
/// [`TickBand::remove`], and the band holds an `Rc` to every target it lists, so an address in the
/// index always belongs to a live listed target and cannot be taken by a new object.
#[derive(Default)]
pub struct TickBand {
    by_order: BTreeMap<u64, TargetRef>,
    order_of: BTreeMap<*const (), u64>,
}

impl TickBand {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.by_order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_order.is_empty()
    }

    pub fn contains(&self, t: &TargetRef) -> bool {
        self.order_of.contains_key(&t.address())
    }

    /// Adds `t` under registration number `order` (which must be larger than every number used
    /// before) unless it is already in the band, where it keeps its place. Returns whether it was added.
    pub fn insert(&mut self, t: TargetRef, order: u64) -> bool {
        let a = t.address();
        if self.order_of.contains_key(&a) {
            return false;
        }
        self.order_of.insert(a, order);
        self.by_order.insert(order, t);
        true
    }

    /// Removes `t` and hands back the band's reference to it, or `None` if it was not in the band.
    pub fn remove(&mut self, t: &TargetRef) -> Option<TargetRef> {
        let order = self.order_of.remove(&t.address())?;
        self.by_order.remove(&order)
    }

    /// Removes every target, releasing the band's references.
    pub fn clear(&mut self) {
        self.order_of.clear();
        self.by_order.clear();
    }

    /// The targets in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &TargetRef> {
        self.by_order.values()
    }
}

/// Hash for target pointers: the address itself. The address is kept as the node's hash when a target is added.
pub struct MessageTargetPtrHash;
impl LibcxxHash<ByAddress<TargetRef>> for MessageTargetPtrHash {
    fn hash(key: &ByAddress<TargetRef>) -> usize {
        key.address() as usize
    }
}

type PendingSet = UnorderedSet<ByAddress<TargetRef>, MessageTargetPtrHash>;

/// A node of the list of delayed additions and removals (`delayed`): it holds whether to add
/// (true) or remove (false), the target (taken with an added reference), and the priority.
pub struct DelayedAddOrRemove {
    pub add: bool,
    pub target: TargetRef,
    pub priority: u32,
}

/// Maps a priority to its band: above 191 is band 0, above 127 band 1, above 63 band 2, otherwise band 3.
pub fn priority_bucket(p: u32) -> usize {
    if p > 191 {
        0
    } else if p > 127 {
        1
    } else if p > 63 {
        2
    } else {
        3
    }
}

/// The mutable state (original offsets).
pub struct State {
    /// Whether Init has already run.
    pub inited: bool,
    /// True while inside `DoAnimationTick`: additions and removals are left for later.
    pub in_tick: bool,
    /// The tick message (`StandardMessage`).
    pub message: Option<Rc<StandardMessage>>,
    /// Minimum delta (2000 in the constructor).
    pub min_delta: u32,
    /// Maximum delta (500000).
    pub max_delta: u32,
    pub current_tick_time: u32,
    /// Tick counter.
    pub tick_count: u32,
    /// Moving average of ticks per second (updated every 8 ticks).
    pub tick_rate: f32,
    /// The bands that run in each phase of 8 ticks (bit i = band i).
    pub phase_masks: [u32; 8],
    /// Pause counter.
    pub pause_count: i32,
    pub step_tick_time_delta: u32,
    /// A requested step (`StepAnimationSystem` or auto-step).
    pub step_pending: bool,
    /// Whether auto-step is on.
    pub auto_step: bool,
    /// Auto-step interval.
    pub auto_step_interval: u32,
    /// A list of `DelayedAddOrRemove`, in insertion order.
    pub delayed: Vec<DelayedAddOrRemove>,
    /// A set (`PendingSet`) of the targets with
    /// a pending addition/removal.
    pub pending: PendingSet,
    /// The 4 bands, each walked in registration order.
    pub buckets: [TickBand; 4],
    /// The time of the last tick of each band.
    pub last_tick: [u32; 4],
    /// The registration number the next target added to a band receives.
    pub next_order: u64,
}

impl State {
    /// Registers `t` in band `band` behind every target registered before it, unless it is
    /// already there. Returns whether it was added.
    pub fn add_to_band(&mut self, band: usize, t: TargetRef) -> bool {
        let order = self.next_order;
        let added = self.buckets[band].insert(t, order);
        if added {
            self.next_order += 1;
        }
        added
    }
}

/// Destruction needs no explicit work: the priority sets, target set, delayed list, two timers and service base drop with the struct.
pub struct AnimationTickManager {
    /// Self handle: Init (the service and tick registration, the message's `this`) and
    /// `me_service` run from `&self` interface methods the game calls through `&dyn`.
    me: Weak<AnimationTickManager>,
    /// Service ID held by the system service base.
    service_id: Cell<u32>,
    /// Whether the system service is running.
    service_running: Cell<bool>,
    /// The timer (`Timer`).
    pub timer: Timer,
    /// The timer of the auto-step (`Timer`).
    pub auto_step_timer: Timer,
    pub st: RefCell<State>,
}

/// Returns whether `obj` supports the serializable interface. The queried pointer is released (dropping the `Rc`) and the query's result is returned. The object's unknown interface is its `Rc` (`MessageTarget2Interface::as_unknown`).
pub fn is_serializable(obj: &Rc<dyn Object>) -> bool {
    framework::object::role::<dyn Serializable, _>(obj).is_some()
}

impl AnimationTickManager {
    /// Creates the tick manager behind an `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| AnimationTickManager {
            me: me.clone(),
            service_id: Cell::new(SERVICE_ANIMATION_TICK_MANAGER),
            service_running: Cell::new(false),
            timer: Timer::new(TIMER_UNITS_MICROSECONDS),
            auto_step_timer: Timer::new(TIMER_UNITS_MICROSECONDS),
            st: RefCell::new(State {
                inited: false,
                in_tick: false,
                message: None,
                // min_delta = 2147483648002000 = (500000 << 32) | 2000.
                min_delta: 2000,
                max_delta: 500_000,
                current_tick_time: 0,
                tick_count: 0,
                tick_rate: 0.0,
                phase_masks: [3, 5, 3, 9, 3, 5, 3, 1],
                pause_count: 0,
                step_tick_time_delta: 100_000,
                step_pending: false,
                auto_step: false,
                auto_step_interval: 0,
                delayed: Vec::new(),
                pending: PendingSet::new(),
                buckets: [TickBand::new(), TickBand::new(), TickBand::new(), TickBand::new()],
                last_tick: [0; 4],
                next_order: 0,
            }),
        })
    }

    fn me_service(&self) -> Option<ServiceRef> {
        self.me.upgrade().map(|m| m as ServiceRef)
    }

    /// Processes the pending queue in order: each item is removed (priority -1) or added with its priority, and its target is released. Then both the list and the set are emptied.
    pub fn do_delayed_additions_and_removals(&self) {
        let list = {
            let mut st = self.st.borrow_mut();
            if st.delayed.is_empty() {
                return;
            }
            std::mem::take(&mut st.delayed)
        };
        for e in list {
            if e.add {
                self.add_tickable_object(Some(&e.target), e.priority);
            } else {
                self.remove_tickable_object(Some(&e.target), u32::MAX);
            }
            drop(e.target);
        }
        let mut st = self.st.borrow_mut();
        st.delayed.clear();
        st.pending.clear();
    }

    /// The "inside the tick" branch of Add/RemoveTickableObject: a reference is taken on the target,
    /// it is pushed onto the back of the list (`delayed`) and the target goes into the pending set
    /// (`pending`), if it is not there yet.
    fn delay(&self, add: bool, target: &TargetRef, priority: u32) {
        let mut st = self.st.borrow_mut();
        st.delayed.push(DelayedAddOrRemove { add, target: target.clone(), priority });
        st.pending.insert(ByAddress(target.clone()));
    }

    /// Serialises the manager to the output stream.
    pub fn write_stream(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        // Snapshot of each band in its tick (registration) order; the write below must not hold the borrow.
        let lists: Vec<Vec<TargetRef>> = self.st.borrow().buckets.iter().map(|b| b.iter().cloned().collect()).collect();
        for list in lists {
            s.set_uint32(list.len().trunc::<u32>());
            for t in &list {
                // `v6 = IsSerializable(target); WriteSerializable(s, v6 ? target : NULL)`.
                // The serializable face is the object WriteSerializable queries again (the
                // same object; both interface calls have no side effect).
                let ser = t.as_unknown().and_then(|u| framework::object::role::<dyn Serializable, _>(&u));
                ::av_lib::load_save::write_serializable_rc(s, ser.as_ref());
            }
        }
        !s.get_error()
    }

    /// Reads the manager's state from the input stream.
    pub fn read_stream(&self, s: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        for _p in 0..4 {
            let mut n: u32 = 0;
            s.get_uint32(&mut n);
            for j in 0..n as usize {
                let read = ::av_lib::load_save::read_serializable::<dyn MessageTarget2Interface>(s, false);
                let Ok(Some(t)) = read else { continue };
                if j < 4 {
                    // Bug of the original: the band is j, not the priority read. Targets are
                    // registered in the order they are read.
                    self.st.borrow_mut().add_to_band(j, t);
                }
            }
        }
        !s.get_error()
    }
}

/// The system service interface (0x287fb697) is answered by the class itself, whose `av_base::Service` is the system service subobject. This is the concrete face of the type-safe seams in ARCHITECTURE.md ('Type-safe seams', C), as with `SCExemplarCache`.
impl framework::object::InterfaceId for AnimationTickManager {
    const IID: u32 = IID_IGZ_SYSTEM_SERVICE;
}
framework::role_slot!(AnimationTickManager);

impl Object for AnimationTickManager {
    // The class's own interface IDs return this object; other IDs go to the system service base (0x287fb697). The typed query does not AddRef; the `Rc` is the reference.
    framework::interfaces! { AnimationTickManager {
        dyn AnimationTickManagerInterface,
        dyn Serializable,
        dyn MessageTarget2Interface,
        struct AnimationTickManager,
        dyn Object,
    } }
    // AddRef and Release do no extra work on last release: the `Rc` does the counting.
}

impl MessageTarget2Interface for AnimationTickManager {
    /// Only reads the message's type; always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let _ = msg.get_type();
        true
    }
}

impl Serializable for AnimationTickManager {
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_stream(stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_stream(stream)
    }
    framework::gzclsid! {
        return CLSID_ANIMATION_TICK_MANAGER
    }
}

impl Service for AnimationTickManager {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        SERVICE_PRIORITY
    }
    fn service_tick_priority(&self) -> i32 {
        SERVICE_PRIORITY
    }
    fn is_service_running(&self) -> bool {
        self.service_running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.service_running.set(running);
    }
    fn init(&self) -> bool {
        AnimationTickManagerInterface::init(self)
    }
    fn shutdown(&self) -> bool {
        AnimationTickManagerInterface::shutdown(self)
    }
    /// Returns true without doing anything.
    fn on_tick(&self, _n: u32) -> bool {
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
    fn is_busy(&self) -> bool {
        self.st.try_borrow_mut().is_err()
    }
}

impl AnimationTickManagerInterface for AnimationTickManager {
    fn init(&self) -> bool {
        {
            let mut st = self.st.borrow_mut();
            if st.inited {
                return true;
            }
            st.inited = true;
            st.pause_count = 0;
            st.step_pending = false;
        }
        self.timer.restart();
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me_service()) {
            fw.add_system_service(me.clone());
            fw.add_to_tick(me);
            // GetSystemService(0x86ad10ec, 0x86ad10ed) answers through the interface lookup: the face
            // goes in the app's service registry.
            if let Some(m) = self.me.upgrade() {
                av_iface::prelude::ctx().add_service_face_any(
                    SERVICE_ANIMATION_TICK_MANAGER,
                    IID_ANIMATION_TICK_MANAGER,
                    m as Rc<dyn AnimationTickManagerInterface>,
                );
            }
        }
        if self.st.borrow().message.is_some() {
            return true;
        }
        let m = StandardMessage::new();
        m.set_type(MSG_ANIMATION_TICK);
        m.set_data(1, std::ptr::from_ref::<Self>(self) as u64);
        m.set_unknown(self.me.upgrade().map(|r| {
            framework::concrete_slot::published::<dyn av_iface::AnimationTickManagerInterface>(r) as Rc<dyn Object>
        }));
        self.st.borrow_mut().message = Some(m);
        true
    }

    fn shutdown(&self) -> bool {
        if !self.st.borrow().inited {
            return true;
        }
        let m = self.st.borrow_mut().message.take();
        if let Some(m) = m {
            m.set_unknown(None);
            drop(m);
        }
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me_service()) {
            fw.remove_from_tick(&me);
            fw.remove_system_service(&me);
            av_iface::prelude::ctx().remove_service(SERVICE_ANIMATION_TICK_MANAGER);
        }
        // Nothing to undo beyond the service base. Releases each pending target and each target in the bands; clearing keeps the sets' bucket counts.
        let mut released: Vec<TargetRef> = Vec::new();
        {
            let mut st = self.st.borrow_mut();
            if !st.delayed.is_empty() {
                released.extend(st.delayed.drain(..).map(|e| e.target));
                st.pending.clear();
            }
            for b in &mut st.buckets {
                released.extend(b.iter().cloned());
                b.clear();
            }
        }
        drop(released);
        {
            let mut st = self.st.borrow_mut();
            st.inited = false;
            st.pause_count = 0;
            st.step_pending = false;
        }
        self.timer.reset();
        true
    }

    fn add_tickable_object(&self, target_ref: Option<&TargetRef>, priority: u32) -> bool {
        let Some(t) = target_ref else { return true };
        if self.st.borrow().in_tick {
            self.delay(true, t, priority);
            return true;
        }
        let b = priority_bucket(priority);
        // A target already in the band keeps its place; a new one ticks after all the others.
        self.st.borrow_mut().add_to_band(b, t.clone());
        true
    }

    fn remove_tickable_object(&self, target_ref: Option<&TargetRef>, priority: u32) -> bool {
        let Some(t) = target_ref else { return true };
        if self.st.borrow().in_tick {
            self.delay(false, t, 0);
            return true;
        }
        let found = if priority == u32::MAX {
            // From band 3 down to band 0.
            let st = self.st.borrow();
            match (0..4).rev().find(|&b| st.buckets[b].contains(t)) {
                Some(b) => b,
                None => return true,
            }
        } else {
            let b = priority_bucket(priority);
            if !self.st.borrow().buckets[b].contains(t) {
                // Not in the priority's band: searches all of them.
                return self.remove_tickable_object(target_ref, u32::MAX);
            }
            b
        };
        // The band's reference is released after the borrow ends.
        let removed = self.st.borrow_mut().buckets[found].remove(t);
        drop(removed);
        true
    }

    fn find_tickable_object(&self, target_ref: Option<&TargetRef>, priority: u32) -> bool {
        let Some(t) = target_ref else { return false };
        let st = self.st.borrow();
        if priority == u32::MAX {
            (0..4).rev().any(|b| st.buckets[b].contains(t))
        } else {
            st.buckets[priority_bucket(priority)].contains(t)
        }
    }

    /// Moves a target to a new priority: holds its own reference, removes it (priority -1), re-adds it at the new priority, then releases it.
    fn set_new_priority(&self, target_ref: Option<&TargetRef>, new_priority: u32) {
        let held = target_ref.cloned();
        self.remove_tickable_object(held.as_ref(), u32::MAX);
        self.add_tickable_object(held.as_ref(), new_priority);
        drop(held);
    }

    fn do_animation_tick(&self) -> u32 {
        let (phase, msg) = {
            let mut st = self.st.borrow_mut();
            if st.in_tick {
                return 0;
            }
            let prev = st.current_tick_time;
            st.tick_count = st.tick_count.wrapping_add(1);
            st.in_tick = true;
            let t = self.timer.get_elapsed_time();
            st.current_tick_time = t;
            if t == u32::MAX {
                self.timer.restart();
                st.current_tick_time = prev;
            }
            let phase = (st.tick_count & 7) as usize;
            if phase == 0 {
                let d = 3u32.wrapping_sub(prev).wrapping_add(st.current_tick_time);
                let rate = 1_000_000.0f32 / d.to_f32_lossy();
                st.tick_rate = (rate - st.tick_rate) * 0.125f32 + st.tick_rate;
            }
            (phase, st.message.clone())
        };

        // Auto-step (`auto_step`): with the pause on, the timer `auto_step_timer` asks for a step
        // at each interval.
        let (auto, paused, iv) = {
            let st = self.st.borrow();
            (st.auto_step, st.pause_count != 0, st.auto_step_interval)
        };
        if auto && paused && self.auto_step_timer.get_elapsed_time() >= iv {
            self.st.borrow_mut().step_pending = true;
            self.auto_step_timer.reset();
        }
        let run = {
            let st = self.st.borrow();
            st.pause_count == 0 || st.step_pending
        };

        let mut ret: u32 = 0;
        if run {
            ret = self.st.borrow().min_delta;
            for i in 0..4usize {
                let mask = self.st.borrow().phase_masks[phase];
                if (mask >> i) & 1 == 0 {
                    continue;
                }
                let targets: Option<(u32, Vec<TargetRef>)> = {
                    let mut st = self.st.borrow_mut();
                    if st.buckets[i].is_empty() {
                        None
                    } else {
                        let last = st.last_tick[i];
                        let now = if st.step_pending {
                            let v = st.step_tick_time_delta.wrapping_add(last);
                            st.current_tick_time = v;
                            v
                        } else {
                            st.current_tick_time
                        };
                        let d = now.wrapping_sub(last).min(st.max_delta);
                        let delta = st.min_delta.max(d);
                        // Snapshot of the band in registration order.
                        Some((delta, st.buckets[i].iter().cloned().collect()))
                    }
                };
                if let Some((delta, list)) = targets {
                    let m = msg.as_ref().expect("+0x48: the tick message leaves Init");
                    // SetData2 carries delta, the microseconds since the band's last tick.
                    // SetData3 is the bit pattern of the float `delta * 0.001` (milliseconds), not an integer: every receiver reads it back as a float.
                    // An integer here froze the traffic lights (TickIntersections got a denormal dt), so red stayed red (B0383).
                    m.set_data(2, u64::from(delta));
                    let ms = delta.to_f32_lossy() * 0.001f32;
                    m.set_data(3, u64::from(ms.to_bits()));
                    let mref: MessageRef = m.clone();
                    for t in list {
                        let skip = {
                            let st = self.st.borrow();
                            !st.pending.is_empty() && st.pending.contains(&ByAddress(t.clone()))
                        };
                        if !skip {
                            t.do_message(&mref);
                        }
                    }
                    if ret <= self.st.borrow().min_delta {
                        ret = delta;
                    }
                }
                let mut st = self.st.borrow_mut();
                st.last_tick[i] = st.current_tick_time;
            }
            let mut st = self.st.borrow_mut();
            if st.step_pending {
                st.step_pending = false;
            }
        }
        let has_delayed = {
            let mut st = self.st.borrow_mut();
            st.in_tick = false;
            !st.delayed.is_empty()
        };
        if has_delayed {
            self.do_delayed_additions_and_removals();
        }
        ret
    }

    fn get_current_tick_time(&self) -> i32 {
        self.st.borrow().current_tick_time.cast_signed()
    }

    fn set_min_and_max_tick_time_deltas(&self, min_delta: u32, max_delta: u32) {
        let mut st = self.st.borrow_mut();
        st.min_delta = min_delta;
        st.max_delta = max_delta;
        if min_delta == 0 {
            st.min_delta = 1;
        }
        if st.min_delta <= max_delta {
            return;
        }
        st.max_delta = st.min_delta;
    }

    /// Sets whether the animation system is paused, based on the given flag.
    fn pause_animation_system(&self, paused: bool) {
        let mut st = self.st.borrow_mut();
        if paused {
            if st.auto_step && st.pause_count <= 0 {
                self.auto_step_timer.restart();
            }
            st.pause_count = st.pause_count.wrapping_add(1);
        } else {
            st.pause_count = st.pause_count.wrapping_sub(1);
        }
    }

    /// Reports whether the animation system is paused, i.e. whether its pause state field is greater than zero.
    fn is_animation_system_paused(&self) -> bool {
        self.st.borrow().pause_count > 0
    }

    /// Enables or disables automatic stepping of the animation system, taking a flag and an unsigned integer parameter.
    fn enable_auto_step(&self, enabled: bool, interval: u32) {
        let mut st = self.st.borrow_mut();
        st.auto_step_interval = interval;
        if st.auto_step == enabled {
            return;
        }
        st.auto_step = enabled;
        if enabled {
            self.auto_step_timer.restart();
        } else {
            self.auto_step_timer.reset();
        }
    }

    /// Sets the time delta applied on each step tick.
    fn set_step_tick_time_delta(&self, delta: u32) {
        self.st.borrow_mut().step_tick_time_delta = delta;
    }

    /// Steps the animation system. If it is not paused, this pauses it. If it is already paused, this requests a single step.
    fn step_animation_system(&self) {
        if !self.is_animation_system_paused() {
            self.pause_animation_system(true);
            return;
        }
        self.st.borrow_mut().step_pending = true;
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stream_tests;

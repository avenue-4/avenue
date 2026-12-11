//! The sound system service.
//! It owns the 20 ms callback timer, the queue of sound events, the update target lists (20 ms and 250 ms), the renderers, the event handlers, the 3D listener state, the extension → data source class map and the property/instance caches.
//! Behaviour worth knowing:
//! - `SetMasterVolume` does NOT store the new value (it only reads the old `masterVolume` and passes it to the renderers), so the master volume stays 1024 for the whole game.
//! - Update drains queued events for at most 25 ms of real time, then calls every 20 ms target, and the 250 ms list when its timer passed 250 ms.
//! - Events are dispatched only when a renderer is registered (`DoMessage`).
//! - Registration changes requested while a list is being walked are deferred: target changes are applied only at the end of `UpdateTargets` (which runs only while updates are enabled), handler changes at the end of `DoEvent`; `EnumerateTargets` / `FindPlayingSnd` / `IsSndPlaying` / Panic leave them pending.
//! - The timer callback passes the time since the previous call (0 when the clock went backwards).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

use crate::clock::{self, Timer};
use crate::com::{self, DynObj, Object, thin};
use crate::gzsound::event::SndEvent;
use crate::gzsound::instance_cache::SndInstanceCache;
use crate::gzsound::property_cache::SndPropertyCache;
use crate::ids;
use crate::interfaces::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Callback timer period (CallbackTimer set to 20 ms in Init).
pub const TIMER_PERIOD_MS: u64 = 20;
/// Update stops draining events after this much real time.
pub const EVENT_DRAIN_BUDGET_MS: u32 = 25;
/// Interval of the slow update list.
pub const SLOW_LIST_MS: u32 = 250;
/// Most 20 ms ticks [`SndSys::pump`] fires in one call.
pub const MAX_CATCH_UP: u32 = 250;
/// This exists only in Avenue: a 20 ms tick overdue by more than this means the host stopped
/// pumping (window minimized, App Nap, a debugger); [`SndSys::pump`] then skips the gap on the
/// sound clock ([`clock::skip_stall`]) instead of catching it up. One second keeps ordinary frame
/// hitches (and loading screens' shorter stalls) caught up as before.
pub const STALL_THRESHOLD_MS: u64 = 1000;

/// A function called for each update target by `EnumerateTargets`; returning
/// false stops the walk.
pub type TargetEnumFn<'a> = dyn FnMut(&Rc<dyn SndUpdateTarget>) -> bool + 'a;

pub struct SndSys {
    /// Self handle (the target Init subscribes is `this`): an inherent method that must hand out
    /// its own `Rc` without a receiver for it (`Init` is also called through `&self` faces).
    /// Plain-data scalar state (flags, counters, timers, listener, extension map).
    st: RefCell<SndSysState>,
    me: RefCell<Weak<SndSys>>,
    /// The message server 2 and target registered on init for the sound event message, which shutdown removes.
    notification: RefCell<Option<(Rc<dyn MessageServer2Interface>, TargetRef)>>,
    /// f60: MessageQueue2 (created in Init).
    queue: RefCell<Option<VecDeque<Rc<SndEvent>>>>,
    /// fb8 / fd0: 20 ms and 250 ms targets.
    targets_fast: RefCell<Vec<Rc<dyn SndUpdateTarget>>>,
    targets_slow: RefCell<Vec<Rc<dyn SndUpdateTarget>>>,
    /// fe8 / f100: adds deferred while walking.
    pending_fast: RefCell<Vec<Rc<dyn SndUpdateTarget>>>,
    pending_slow: RefCell<Vec<Rc<dyn SndUpdateTarget>>>,
    /// f118: removes deferred while walking.
    pending_remove: RefCell<Vec<Rc<dyn SndUpdateTarget>>>,
    /// f148
    renderers: RefCell<Vec<Rc<dyn SndRenderer>>>,
    /// f178 (`push_front` order), f190 deferred adds, f1a8 deferred removes.
    handlers: RefCell<VecDeque<Rc<dyn SndEventHandler>>>,
    pending_handler_add: RefCell<Vec<Rc<dyn SndEventHandler>>>,
    pending_handler_remove: RefCell<Vec<Rc<dyn SndEventHandler>>>,
    /// f1f0: objects released on the mainline (cleared after each `DoEvent`).
    mainline_release: RefCell<Vec<Rc<dyn Object>>>,
    /// f220 / f228
    property_cache: RefCell<Option<Rc<SndPropertyCache>>>,
    instance_cache: RefCell<Option<Rc<SndInstanceCache>>>,
}

/// Plain-data state of [`SndSys`]: everything that is not a shared handle or callback.
#[derive(Clone, Debug)]
struct SndSysState {
    service_id: u32,
    /// The data directory was set explicitly.
    data_dir_set: bool,
    data_directory: String,
    enabled: bool,
    init_flag: bool,
    updates_enabled: bool,
    /// `UnregisterTarget` becomes a no-op once set.
    shutting_down: bool,
    test_mode: bool,
    /// Clock time of the next 20 ms callback tick, `None` when stopped.
    callback_timer: Option<u64>,
    time_last_call: u32,
    /// Update-list walk depth.
    enumerating: u32,
    /// `DoEvent` depth.
    dispatching: u32,
    master_volume: i32,
    slow_timer: Timer,
    elapsed_timer: Option<Timer>,
    /// Extension (lower case, no dot) to class id.
    ext_class_ids: BTreeMap<String, u32>,
    listener: ListenerState,
}

impl Default for SndSysState {
    fn default() -> Self {
        Self {
            service_id: ids::SERVICE_GZSNDSYS,
            data_dir_set: false,
            data_directory: String::new(),
            enabled: true,
            init_flag: false,
            updates_enabled: true,
            shutting_down: false,
            test_mode: false,
            callback_timer: None,
            time_last_call: 0,
            enumerating: 0,
            dispatching: 0,
            master_volume: 1024,
            slow_timer: Timer::new(),
            elapsed_timer: None,
            ext_class_ids: BTreeMap::new(),
            listener: ListenerState::default(),
        }
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<SndSysState>;
};

#[derive(Clone, Copy, Debug)]
struct ListenerState {
    position: [f32; 3],
    orientation: [f32; 6],
    velocity: [f32; 3],
    doppler: f32,
    rolloff: f32,
    distance: f32,
}

impl Default for ListenerState {
    fn default() -> Self {
        // Construction sets orientation[1] and rolloff to 1.0; everything else starts at 0.
        Self {
            position: [0.0; 3],
            orientation: [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            velocity: [0.0; 3],
            doppler: 0.0,
            rolloff: 1.0,
            distance: 0.0,
        }
    }
}

impl SndSys {
    /// Creates the service; its class ID is -467867139.
    pub fn new() -> Rc<Self> {
        let sys = Rc::new(SndSys {
            st: RefCell::new(SndSysState::default()),
            me: RefCell::new(Weak::new()),
            notification: RefCell::new(None),
            queue: RefCell::new(None),
            targets_fast: RefCell::new(Vec::new()),
            targets_slow: RefCell::new(Vec::new()),
            pending_fast: RefCell::new(Vec::new()),
            pending_slow: RefCell::new(Vec::new()),
            pending_remove: RefCell::new(Vec::new()),
            renderers: RefCell::new(Vec::new()),
            handlers: RefCell::new(VecDeque::new()),
            pending_handler_add: RefCell::new(Vec::new()),
            pending_handler_remove: RefCell::new(Vec::new()),
            mainline_release: RefCell::new(Vec::new()),
            property_cache: RefCell::new(None),
            instance_cache: RefCell::new(None),
        });
        *sys.me.borrow_mut() = Rc::downgrade(&sys);
        // The constructor takes the data directory from the file system
        // service when there is one.
        if let Some(dir) = com::get_service::<String>(ids::SERVICE_FILESYSTEM) {
            sys.set_data_directory(&dir);
        }
        sys
    }

    pub fn me(self: &Rc<Self>) -> Rc<SndSys> {
        Rc::clone(self)
    }

    // -- system service ---------------------------------------------------

    pub fn get_service_id(&self) -> u32 {
        self.st.borrow().service_id
    }
    pub fn set_service_id(&self, id: u32) {
        self.st.borrow_mut().service_id = id;
    }
    pub fn get_service_priority(&self) -> i32 {
        ids::PRIORITY_GZSNDSYS
    }
    /// Returns the service tick priority the framework reads; it is always 0.
    pub fn get_service_tick_priority(&self) -> i32 {
        0
    }
    /// Always true.
    pub fn is_service_running(&self) -> bool {
        true
    }
    /// Stores nothing.
    pub fn set_service_running(&self, _b: bool) {}
    /// `OnTick` returns 0.
    pub fn on_tick(&self, _dt: u32) -> bool {
        false
    }
    /// `OnIdle` returns 1.
    pub fn on_idle(&self, _dt: u32) -> bool {
        true
    }

    // -- data directory, flags ------------------------------------------------

    pub fn set_data_directory(&self, dir: &str) {
        self.st.borrow_mut().data_directory = dir.to_string();
        self.st.borrow_mut().data_dir_set = true;
    }
    pub fn data_directory(&self) -> String {
        self.st.borrow().data_directory.clone()
    }
    pub fn get_init_flag(&self) -> bool {
        self.st.borrow().init_flag
    }
    pub fn set_init_flag(&self, b: bool) {
        self.st.borrow_mut().init_flag = b;
    }
    pub fn get_enabled_flag(&self) -> bool {
        self.st.borrow().enabled
    }
    pub fn set_enabled_flag(&self, b: bool) -> bool {
        self.st.borrow_mut().enabled = b;
        true
    }
    pub fn set_test_mode(&self, b: bool) {
        self.st.borrow_mut().test_mode = b;
    }
    pub fn get_test_mode(&self) -> bool {
        self.st.borrow().test_mode
    }

    /// Initialises the service.
    pub fn init(&self) -> bool {
        let dir_set = self.st.borrow().data_dir_set;
        if !dir_set && let Some(dir) = com::get_service::<String>(ids::SERVICE_FILESYSTEM) {
            self.set_data_directory(&dir);
        }
        // Registers for the sound event message with the message server.
        // Sound events are not message-server messages in this implementation, so `PostEvent` queues them on the system's own queue and nothing is posted to the server for this type; the target is `DoMessage`, which answers false for a message that is not a sound event.
        if let Some(server) = com::get_service::<Rc<dyn MessageServer2Interface>>(ids::SERVICE_MESSAGESERVER2) {
            let me = self.me.borrow().upgrade();
            let listed = self.notification.borrow().is_some();
            if let (Some(me), false) = (me, listed) {
                let target: TargetRef = me;
                server.add_notification(&target, ids::MSG_SNDSYS_EVENT);
                *self.notification.borrow_mut() = Some((server, target));
            }
        }
        if !self.get_enabled_flag() || self.get_init_flag() {
            return true;
        }
        *self.queue.borrow_mut() = Some(VecDeque::new());
        // Each cache exists only when its class is registered.
        let pc = com::has_class(ids::CLSID_GZSNDPROPERTYCACHE).then(SndPropertyCache::new);
        *self.property_cache.borrow_mut() = pc;
        let ic = com::has_class(ids::CLSID_GZSNDINSTANCECACHE).then(SndInstanceCache::new);
        *self.instance_cache.borrow_mut() = ic;
        let mut t = Timer::new();
        t.start();
        self.st.borrow_mut().elapsed_timer = Some(t);
        self.st.borrow_mut().slow_timer.start();
        // CallbackTimer: SetResolution(20), SetCallbackFunction(
        // SndSys_Timer_CallbackPv, this), StartPeriodic(20, NULL) → its
        // result becomes the init flag.
        self.st.borrow_mut().callback_timer = Some(clock::now_ms() + TIMER_PERIOD_MS);
        self.set_init_flag(true);
        true
    }

    /// Shuts the service down: flags the shutdown (`UnregisterTarget` becomes a no-op), stops the callback and elapsed timers, clears the event handlers, calls `Kill` on every update target that is a SndInterface (fast list, then slow list), clears every list, the extension map and the mainline release list, and drops the caches and the message queue.
    pub fn shutdown(&self) -> bool {
        self.st.borrow_mut().shutting_down = true;
        // Removes the sound event message registration from the message server.
        if let Some((server, target)) = self.notification.borrow_mut().take() {
            server.remove_notification(&target, ids::MSG_SNDSYS_EVENT);
        }
        self.st.borrow_mut().callback_timer = None;
        self.st.borrow_mut().elapsed_timer = None;
        let handlers: Vec<_> = self.handlers.borrow_mut().drain(..).collect();
        drop(handlers);
        self.pending_handler_add.borrow_mut().clear();
        self.pending_handler_remove.borrow_mut().clear();
        self.st.borrow_mut().enumerating += 1;
        let fast = self.targets_fast.borrow().clone();
        let slow = self.targets_slow.borrow().clone();
        for t in fast.iter().chain(slow.iter()) {
            if let Some(snd) = t.clone().query_snd() {
                snd.kill();
            }
        }
        self.st.borrow_mut().enumerating -= 1;
        let targets: Vec<_> =
            self.targets_fast.borrow_mut().drain(..).chain(self.targets_slow.borrow_mut().drain(..)).collect();
        drop(targets);
        self.pending_fast.borrow_mut().clear();
        self.pending_slow.borrow_mut().clear();
        self.pending_remove.borrow_mut().clear();
        self.set_init_flag(false);
        let renderers: Vec<_> = self.renderers.borrow_mut().drain(..).collect();
        drop(renderers);
        self.st.borrow_mut().ext_class_ids.clear();
        let released: Vec<_> = self.mainline_release.borrow_mut().drain(..).collect();
        drop(released);
        let pc = self.property_cache.borrow_mut().take();
        drop(pc);
        let ic = self.instance_cache.borrow_mut().take();
        drop(ic);
        *self.queue.borrow_mut() = None;
        true
    }

    /// Panic: calls `Kill()` on every update target that is a SndInterface.
    pub fn panic(&self) {
        self.st.borrow_mut().enumerating += 1;
        let mut snds: Vec<Rc<dyn SndInterface>> = Vec::new();
        let fast = self.targets_fast.borrow().clone();
        let slow = self.targets_slow.borrow().clone();
        for t in fast.iter().chain(slow.iter()) {
            if let Some(s) = t.clone().query_snd() {
                snds.push(s);
            }
        }
        for s in snds {
            s.kill();
        }
        self.st.borrow_mut().enumerating -= 1;
    }

    // -- timer ------------------------------------------------------------

    /// Returns the elapsed time in ms since init.
    pub fn get_elapsed_time(&self) -> u32 {
        self.st.borrow().elapsed_timer.map(|t| t.elapsed_ms()).unwrap_or(0)
    }

    /// Drives the 20 ms CallbackTimer and the Mac backend's SDL fade
    /// timers, which the original runs on their own threads, each firing
    /// about every 20 ms whatever the main loop does. Call this often from the
    /// host loop: every period that elapsed fires its callback once, in
    /// due-time order across all timers, the sound-system callback stamped
    /// with the time it was due (dt is measured from those stamps). At most
    /// [`MAX_CATCH_UP`] sound-system ticks per call; a longer backlog (a
    /// stalled host, e.g. a debugger) is dropped. A tick overdue by more than
    /// [`STALL_THRESHOLD_MS`] (the host stopped pumping, e.g. a minimized
    /// window) first removes the gap from the sound clock, so the sound
    /// system resumes where it stopped, as the original's timer threads never
    /// fall behind (see [`clock::skip_stall`]).
    pub fn pump(&self) {
        use crate::mac::sdl_timer;
        let pending_due = self.st.borrow().callback_timer;
        if let Some(due) = pending_due {
            let now = clock::now_ms();
            if now > due + STALL_THRESHOLD_MS {
                clock::skip_stall(now - due);
            }
        }
        let now = clock::now_ms();
        let mut ticks = 0;
        let mut callbacks = 0u32;
        loop {
            callbacks += 1;
            if callbacks > 8 * MAX_CATCH_UP {
                sdl_timer::skip_backlog(now);
                break;
            }
            let sys_due = self.st.borrow().callback_timer.filter(|&d| d <= now);
            let sdl_due = sdl_timer::next_due().filter(|&d| d <= now);
            match (sys_due, sdl_due) {
                (None, None) => break,
                (Some(a), Some(b)) if b < a => {
                    sdl_timer::fire_earliest(now);
                }
                (Some(due), _) => {
                    if ticks >= MAX_CATCH_UP {
                        self.st.borrow_mut().callback_timer = Some(now + TIMER_PERIOD_MS);
                        sdl_timer::skip_backlog(now);
                        break;
                    }
                    self.st.borrow_mut().callback_timer = Some(due + TIMER_PERIOD_MS);
                    let elapsed = self.st.borrow().elapsed_timer.map(|tm| tm.elapsed_at(due)).unwrap_or(0);
                    self.timer_callback_at(elapsed);
                    ticks += 1;
                }
                (None, Some(_)) => {
                    sdl_timer::fire_earliest(now);
                }
            }
        }
    }

    /// `SndSys_Timer_CallbackPv`: elapsed time since the previous call
    /// (0 if the clock went backwards) → `HandleTimerCallback`.
    pub fn timer_callback(&self) {
        self.timer_callback_at(self.get_elapsed_time());
    }

    /// The callback with `GetElapsedTime()` = `now`.
    pub fn timer_callback_at(&self, now: u32) {
        let last = self.st.borrow().time_last_call;
        let dt = now.saturating_sub(last);
        self.handle_timer_callback(dt);
        self.st.borrow_mut().time_last_call = now;
    }

    /// `HandleTimerCallback` → Update (vtable f88).
    pub fn handle_timer_callback(&self, dt: u32) {
        self.update(dt);
    }

    /// Updates the service.
    pub fn update(&self, dt: u32) -> bool {
        if !self.get_init_flag() {
            return false;
        }
        let start = self.get_elapsed_time();
        loop {
            let msg = match self.queue.borrow_mut().as_mut() {
                Some(q) => q.pop_front(),
                None => None,
            };
            let Some(msg) = msg else { break };
            self.do_message(&msg);
            drop(msg);
            if self.get_elapsed_time().wrapping_sub(start) > EVENT_DRAIN_BUDGET_MS {
                break;
            }
        }
        self.update_targets(dt.cast_signed());
        true
    }

    /// Walks the update targets, calling `Update(dt)` on each; never stops the walk.
    fn update_targets(&self, dt: i32) {
        if !self.st.borrow().updates_enabled {
            return;
        }
        self.st.borrow_mut().enumerating += 1;
        let fast = self.targets_fast.borrow().clone();
        for t in &fast {
            t.update(dt);
        }
        let fire_slow = self.st.borrow().slow_timer.elapsed_ms() > SLOW_LIST_MS;
        if fire_slow {
            self.st.borrow_mut().slow_timer.restart();
            let slow = self.targets_slow.borrow().clone();
            for t in &slow {
                t.update(dt);
            }
        }
        self.st.borrow_mut().enumerating -= 1;
        if self.st.borrow().enumerating == 0 {
            self.flush_pending_targets();
        }
    }

    fn flush_pending_targets(&self) {
        loop {
            let t = {
                let mut p = self.pending_remove.borrow_mut();
                if p.is_empty() { None } else { Some(p.remove(0)) }
            };
            let Some(t) = t else { break };
            self.unregister_target(&t);
        }
        loop {
            let t = {
                let mut p = self.pending_fast.borrow_mut();
                if p.is_empty() { None } else { Some(p.remove(0)) }
            };
            let Some(t) = t else { break };
            self.register_target(t, 20);
        }
        loop {
            let t = {
                let mut p = self.pending_slow.borrow_mut();
                if p.is_empty() { None } else { Some(p.remove(0)) }
            };
            let Some(t) = t else { break };
            self.register_target(t, 250);
        }
    }

    pub fn enable_updates(&self) -> bool {
        self.st.borrow_mut().updates_enabled = true;
        true
    }
    pub fn disable_updates(&self) -> bool {
        self.st.borrow_mut().updates_enabled = false;
        true
    }

    /// Registers a target: interval 20 goes to the fast list, anything else to the 250 ms list; a target is first unregistered so it has at most one entry.
    pub fn register_target(&self, target: Rc<dyn SndUpdateTarget>, interval: SndCallbackInterval) -> bool {
        if self.st.borrow().enumerating == 0 {
            self.unregister_target(&target);
            if interval == 20 {
                self.targets_fast.borrow_mut().push(target);
            } else {
                self.targets_slow.borrow_mut().push(target);
            }
        } else if interval == 20 {
            self.pending_fast.borrow_mut().push(target);
        } else {
            self.pending_slow.borrow_mut().push(target);
        }
        true
    }

    /// Unregisters a target (no-op while shutting down; deferred while a list is being walked).
    pub fn unregister_target(&self, target: &Rc<dyn SndUpdateTarget>) -> bool {
        if self.st.borrow().shutting_down {
            return true;
        }
        if self.st.borrow().enumerating == 0 {
            let id = thin(target);
            let removed = {
                let mut f = self.targets_fast.borrow_mut();
                f.iter().position(|t| thin(t) == id).map(|i| f.remove(i))
            };
            drop(removed);
            let removed = {
                let mut s = self.targets_slow.borrow_mut();
                s.iter().position(|t| thin(t) == id).map(|i| s.remove(i))
            };
            drop(removed);
        } else {
            self.pending_remove.borrow_mut().push(target.clone());
        }
        true
    }

    /// Enumerates targets: fast list then slow list; stops when the callback returns false (in each list) and returns its last result.
    pub fn enumerate_targets(&self, f: &mut TargetEnumFn<'_>) -> bool {
        self.st.borrow_mut().enumerating += 1;
        let mut result = true;
        let fast = self.targets_fast.borrow().clone();
        for t in &fast {
            result = f(t);
            if !result {
                break;
            }
        }
        let slow = self.targets_slow.borrow().clone();
        for t in &slow {
            result = f(t);
            if !result {
                break;
            }
        }
        self.st.borrow_mut().enumerating -= 1;
        result
    }

    /// Finds the first update target that is a SndInterface with `GetID()` equal to `id`, queried for `iid`.
    pub fn find_playing_gzsnd(&self, id: u32, iid: u32) -> Option<DynObj> {
        let mut found: Option<Rc<dyn SndInterface>> = None;
        self.enumerate_targets(&mut |t| {
            if let Some(s) = t.clone().query_snd()
                && s.get_id() == id
            {
                found = Some(s);
                return false;
            }
            true
        });
        found.and_then(|s| s.clone().by_id(iid))
    }

    /// Returns whether an update target sound has that id.
    pub fn is_snd_playing(&self, id: u32) -> bool {
        let mut found = false;
        self.enumerate_targets(&mut |t| {
            if let Some(s) = t.clone().query_snd()
                && s.get_id() == id
            {
                found = true;
                return false;
            }
            true
        });
        found
    }

    /// Adds an object to the mainline release list.
    pub fn add_to_mainline_release_list(&self, obj: Rc<dyn Object>) -> bool {
        self.mainline_release.borrow_mut().push(obj);
        true
    }

    // -- renderers --------------------------------------------------------

    pub fn register_renderer(&self, r: Rc<dyn SndRenderer>) -> bool {
        if !self.is_registered_renderer(&r) {
            self.renderers.borrow_mut().push(r);
        }
        true
    }
    pub fn unregister_renderer(&self, r: &Rc<dyn SndRenderer>) -> bool {
        let id = thin(r);
        let removed = {
            let mut v = self.renderers.borrow_mut();
            v.iter().position(|x| thin(x) == id).map(|i| v.remove(i))
        };
        removed.is_some()
    }
    /// `UnregisterRenderer` by object address (a renderer being destroyed).
    pub fn unregister_renderer_addr(&self, addr: usize) -> bool {
        let removed = {
            let mut v = self.renderers.borrow_mut();
            v.iter().position(|x| thin(x) == addr).map(|i| v.remove(i))
        };
        removed.is_some()
    }

    pub fn is_registered_renderer(&self, r: &Rc<dyn SndRenderer>) -> bool {
        let id = thin(r);
        self.renderers.borrow().iter().any(|x| thin(x) == id)
    }
    pub fn num_renderers(&self) -> u32 {
        self.renderers.borrow().len().trunc::<u32>()
    }

    // -- master volume ------------------------------------------------------

    pub fn get_master_volume(&self) -> i32 {
        self.st.borrow().master_volume
    }

    /// Calls `SetMasterVolume` on every renderer with the current stored value and never stores `v`, so the master volume stays 1024 for the whole game.
    pub fn set_master_volume(&self, _v: i32) -> bool {
        let renderers = self.renderers.borrow().clone();
        for r in renderers {
            r.set_master_volume(self.st.borrow().master_volume);
        }
        true
    }

    // -- events -------------------------------------------------------------

    /// `RegisterEventHandler`: `push_front` (newest handler first), deferred
    /// while dispatching.
    pub fn register_event_handler(&self, h: Rc<dyn SndEventHandler>) -> bool {
        if self.st.borrow().dispatching == 0 {
            self.unregister_event_handler(&h);
            self.handlers.borrow_mut().push_front(h);
        } else {
            // f190 is filled with push_front and drained from the front, so
            // handlers registered during a dispatch are re-registered in
            // reverse order.
            self.pending_handler_add.borrow_mut().insert(0, h);
        }
        true
    }

    pub fn unregister_event_handler(&self, h: &Rc<dyn SndEventHandler>) -> bool {
        if self.st.borrow().dispatching == 0 {
            let id = thin(h);
            let removed = {
                let mut v = self.handlers.borrow_mut();
                v.iter().position(|x| thin(x) == id).and_then(|i| v.remove(i))
            };
            drop(removed);
        } else {
            self.pending_handler_remove.borrow_mut().push(h.clone());
        }
        true
    }

    /// `EventCreate(event_id`, …, d1..d4).
    pub fn event_create(&self, event_id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Rc<SndEvent> {
        SndEvent::with_data(event_id, d1, d2, d3, d4)
    }

    /// PostEvent(SndEventStd*): queues the event.
    pub fn post_event(&self, evt: Rc<SndEvent>) -> bool {
        match self.queue.borrow_mut().as_mut() {
            Some(q) => {
                q.push_back(evt);
                true
            }
            None => false,
        }
    }

    /// PostEvent(id, d1, d2, d3, d4).
    pub fn post_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_data(0, u64::from(d1));
        e.set_data(1, u64::from(d2));
        e.set_data(2, u64::from(d3));
        e.set_data(3, u64::from(d4));
        self.post_event(e)
    }

    /// PostEvent(id, Object*, d1, d2, d3, d4).
    pub fn post_event_unknown(&self, id: u32, u: Option<Rc<dyn Object>>, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_igz_unknown(u);
        e.set_data(0, u64::from(d1));
        e.set_data(1, u64::from(d2));
        e.set_data(2, u64::from(d3));
        e.set_data(3, u64::from(d4));
        self.post_event(e)
    }

    /// PostEvent(id, StringInterface*, d1, d2, d3, d4): only the string is set;
    /// the four integers are ignored by the original.
    pub fn post_event_string(&self, id: u32, s: Option<&str>, _d1: u32, _d2: u32, _d3: u32, _d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_string(s.map(std::string::ToString::to_string));
        self.post_event(e)
    }

    /// DoEvent(id, d1, d2, d3, d4): dispatch now.
    pub fn do_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_data(0, u64::from(d1));
        e.set_data(1, u64::from(d2));
        e.set_data(2, u64::from(d3));
        e.set_data(3, u64::from(d4));
        self.do_event(&e)
    }

    /// DoEvent(id, Object*, d1..d4).
    pub fn do_event_unknown(&self, id: u32, u: Option<Rc<dyn Object>>, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_igz_unknown(u);
        e.set_data(0, u64::from(d1));
        e.set_data(1, u64::from(d2));
        e.set_data(2, u64::from(d3));
        e.set_data(3, u64::from(d4));
        self.do_event(&e)
    }

    /// DoEvent(id, StringInterface*, …): only the string is set.
    pub fn do_event_string(&self, id: u32, s: Option<&str>, _d1: u32, _d2: u32, _d3: u32, _d4: u32) -> bool {
        let e = SndEvent::new();
        e.set_event_id(id);
        e.set_string(s.map(std::string::ToString::to_string));
        self.do_event(&e)
    }

    /// Runs the event handlers in order until one returns true; then applies the deferred handler changes and the mainline release list.
    pub fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.st.borrow_mut().dispatching += 1;
        let handlers: Vec<_> = self.handlers.borrow().iter().cloned().collect();
        let mut handled = false;
        for h in handlers {
            if h.do_event(evt) {
                handled = true;
                break;
            }
        }
        self.st.borrow_mut().dispatching -= 1;
        if self.st.borrow().dispatching == 0 {
            loop {
                let h = {
                    let mut p = self.pending_handler_add.borrow_mut();
                    if p.is_empty() { None } else { Some(p.remove(0)) }
                };
                let Some(h) = h else { break };
                self.register_event_handler(h);
            }
            loop {
                let h = {
                    let mut p = self.pending_handler_remove.borrow_mut();
                    if p.is_empty() { None } else { Some(p.remove(0)) }
                };
                let Some(h) = h else { break };
                self.unregister_event_handler(&h);
            }
        }
        let released: Vec<_> = self.mainline_release.borrow_mut().drain(..).collect();
        drop(released);
        handled
    }

    /// Handles sound-system messages only, and only while a renderer is registered.
    pub fn do_message(&self, evt: &Rc<SndEvent>) -> bool {
        if evt.msg_type() != ids::MSG_SNDSYS_EVENT {
            return false;
        }
        if self.num_renderers() != 0 {
            return self.do_event(evt);
        }
        true
    }

    /// Number of queued events (diagnostics).
    pub fn queued_events(&self) -> usize {
        self.queue.borrow().as_ref().map_or(0, std::collections::VecDeque::len)
    }

    // -- caches -------------------------------------------------------------

    pub fn get_snd_property_cache(&self) -> Option<Rc<SndPropertyCache>> {
        self.property_cache.borrow().clone()
    }
    pub fn get_snd_instance_cache(&self) -> Option<Rc<SndInstanceCache>> {
        self.instance_cache.borrow().clone()
    }

    // -- extension → default data source class -----------------------------

    fn normalize_ext(ext: &str) -> String {
        let mut s = ext.to_lowercase();
        s = s.trim().to_string();
        if let Some(rest) = s.strip_prefix('.') {
            s = rest.to_string();
        }
        s
    }

    /// `SetExtensionDefaultDataSourceClassId`: lower case, trimmed, leading
    /// '.' removed; empty extensions are refused.
    pub fn set_extension_default_data_source_class_id(&self, ext: &str, clsid: u32) -> bool {
        let e = Self::normalize_ext(ext);
        if e.is_empty() {
            return false;
        }
        self.st.borrow_mut().ext_class_ids.insert(e, clsid);
        true
    }

    pub fn get_extension_default_data_source_class_id(&self, ext: &str) -> Option<u32> {
        let e = Self::normalize_ext(ext);
        self.st.borrow().ext_class_ids.get(&e).copied()
    }

    pub fn get_num_extension_default_data_source_class_id_mappings(&self) -> u32 {
        self.st.borrow().ext_class_ids.len().trunc::<u32>()
    }

    pub fn get_extension_default_data_source_class_id_mapping_class_id(&self, i: u32) -> Option<u32> {
        self.st.borrow().ext_class_ids.values().nth(i as usize).copied()
    }

    /// Starts from the entry keyed by `from`, advances `i` entries, and returns that key. `None` when `from` names no entry or the walk passes the end, so with an empty `from` it always fails.
    pub fn extension_default_data_source_class_id_mapping_extension(&self, i: u32, from: &str) -> Option<String> {
        let st = self.st.borrow();
        let map = &st.ext_class_ids;
        let keys: Vec<&String> = map.keys().collect();
        let start = keys.iter().position(|k| k.as_str() == from)?;
        keys.get(start + i as usize).map(|k| (*k).clone())
    }

    // -- 3D listener --------------------------------------------------------

    pub fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        let l = self.st.borrow().listener;
        *x = l.position[0];
        *y = l.position[1];
        *z = l.position[2];
    }
    /// `SetPosition`: stores, then `SetPosition` on every renderer's listener.
    pub fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        self.st.borrow_mut().listener.position = [x, y, z];
        self.for_each_listener(|l| {
            l.set_position(x, y, z);
        });
        true
    }
    #[allow(clippy::too_many_arguments)]
    pub fn get_orientation(&self, a: &mut f32, b: &mut f32, c: &mut f32, d: &mut f32, e: &mut f32, f: &mut f32) {
        let o = self.st.borrow().listener.orientation;
        *a = o[0];
        *b = o[1];
        *c = o[2];
        *d = o[3];
        *e = o[4];
        *f = o[5];
    }
    /// `SetOrientation`: stores, then `SetOrientation` on every renderer's listener.
    pub fn set_orientation(&self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> bool {
        self.st.borrow_mut().listener.orientation = [a, b, c, d, e, f];
        self.for_each_listener(|l| {
            l.set_orientation(a, b, c, d, e, f);
        });
        true
    }
    pub fn get_velocity(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        let l = self.st.borrow().listener;
        *x = l.velocity[0];
        *y = l.velocity[1];
        *z = l.velocity[2];
    }
    /// `SetVelocity`: stores, then `SetVelocity` on every renderer's `ListenerEx`.
    pub fn set_velocity(&self, x: f32, y: f32, z: f32) -> bool {
        self.st.borrow_mut().listener.velocity = [x, y, z];
        self.for_each_listener_ex(|ex| {
            ex.set_velocity(x, y, z);
        });
        true
    }
    /// `GetAll`: position, velocity, orientation (in that output order).
    pub fn get_all(&self, out: &mut [f32; 12]) {
        let l = self.st.borrow().listener;
        out[0..3].copy_from_slice(&l.position);
        out[3..6].copy_from_slice(&l.velocity);
        out[6..12].copy_from_slice(&l.orientation);
    }
    pub fn get_doppler_factor(&self, f: &mut f32) {
        *f = self.st.borrow().listener.doppler;
    }
    pub fn set_doppler_factor(&self, f: f32) -> bool {
        self.st.borrow_mut().listener.doppler = f;
        self.for_each_listener_ex(|ex| {
            ex.set_doppler_factor(f);
        });
        true
    }
    pub fn get_rolloff_factor(&self, f: &mut f32) {
        *f = self.st.borrow().listener.rolloff;
    }
    pub fn set_rolloff_factor(&self, f: f32) -> bool {
        self.st.borrow_mut().listener.rolloff = f;
        self.for_each_listener_ex(|ex| {
            ex.set_rolloff_factor(f);
        });
        true
    }
    pub fn get_distance_factor(&self, f: &mut f32) {
        *f = self.st.borrow().listener.distance;
    }
    pub fn set_distance_factor(&self, f: f32) -> bool {
        self.st.borrow_mut().listener.distance = f;
        self.for_each_listener_ex(|ex| {
            ex.set_distance_factor(f);
        });
        true
    }

    fn for_each_listener(&self, mut f: impl FnMut(&Rc<dyn Snd3DListenerInterface>)) {
        let renderers = self.renderers.borrow().clone();
        for r in renderers {
            if let Some(l) = r.clone().query_listener() {
                f(&l);
            }
        }
    }

    fn for_each_listener_ex(&self, mut f: impl FnMut(&Rc<dyn Snd3DListenerEx>)) {
        let renderers = self.renderers.borrow().clone();
        for r in renderers {
            if let Some(ex) = r.clone().query_listener_ex() {
                f(&ex);
            }
        }
    }

    /// Calls `CommitDeferredSettings` on every renderer's listener.
    pub fn commit_deferred_settings(&self) -> bool {
        self.for_each_listener(|l| l.commit_deferred_settings());
        true
    }

    /// Ignores its arguments and pushes the stored listener state to every renderer's listener: velocity (when it has the Ex interface), orientation, position. Returns true.
    pub fn set_all(&self, _v: [f32; 12]) -> bool {
        let l = self.st.borrow().listener;
        let renderers = self.renderers.borrow().clone();
        for r in renderers {
            let Some(listener) = r.clone().query_listener() else {
                continue;
            };
            if let Some(ex) = r.clone().query_listener_ex() {
                ex.set_velocity(l.velocity[0], l.velocity[1], l.velocity[2]);
            }
            let o = l.orientation;
            listener.set_orientation(o[0], o[1], o[2], o[3], o[4], o[5]);
            listener.set_position(l.position[0], l.position[1], l.position[2]);
        }
        true
    }

    /// `AsSnd3DListener` (vtable f18): the sound system itself as a listener
    /// (what `AudioListener` drives).
    pub fn as_igzsnd3d_listener(self: &Rc<Self>) -> Option<Rc<dyn Snd3DListenerInterface>> {
        Some(Rc::clone(self) as Rc<dyn Snd3DListenerInterface>)
    }

    /// `AsSnd3DListenerEx` (vtable f20).
    pub fn as_igzsnd3d_listener_ex(self: &Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>> {
        Some(Rc::clone(self) as Rc<dyn Snd3DListenerEx>)
    }

    /// `InitializeEffectsBus` / `SetEffectMasterLevel`: the result starts at 1 and is `ANDed` over the renderers that answer SndEaRendererEffects; no Mac renderer does, so both return true.
    pub fn initialize_effects_bus(&self, _a: i32, _b: f32, _c: i32, _d: i32, _e: i32) -> bool {
        true
    }
    pub fn set_effect_master_level(&self, _a: i32, _b: f32) -> bool {
        true
    }
}

crate::concrete_face!(SndSys = ids::IID_IGZSNDSYS);

impl Object for SndSys {
    // Queries: 1, SndSysInterface, SystemServiceInterface and the message target return the object; 0x406077d2 / 0x5b30e7b3 return its 3D listener interfaces; 0xab79e31c returns its SndEaRendererEffects part.
    framework::interfaces! { SndSys {
        dyn Object,
        id ids::IID_IGZSNDSYS => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZMESSAGETARGET2 => |s| s.clone() as framework::DynObj,
        dyn Snd3DListenerInterface,
        dyn Snd3DListenerEx,
        id ids::IID_IGZSNDEARENDEREREFFECTS => |s| s.clone() as framework::DynObj,
    } }
}

/// The sound system's own methods for the 3D listener interface.
impl Snd3DListenerInterface for SndSys {
    fn init(&self) -> bool {
        SndSys::init(self)
    }
    fn shutdown(&self) -> bool {
        SndSys::shutdown(self)
    }
    fn commit_deferred_settings(&self) {
        SndSys::commit_deferred_settings(self);
    }
    fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        SndSys::get_position(self, x, y, z);
    }
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        SndSys::set_position(self, x, y, z)
    }
    fn get_orientation(&self, fx: &mut f32, fy: &mut f32, fz: &mut f32, tx: &mut f32, ty: &mut f32, tz: &mut f32) {
        SndSys::get_orientation(self, fx, fy, fz, tx, ty, tz);
    }
    fn set_orientation(&self, fx: f32, fy: f32, fz: f32, tx: f32, ty: f32, tz: f32) -> bool {
        SndSys::set_orientation(self, fx, fy, fz, tx, ty, tz)
    }
    fn as_ex(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>> {
        self.as_igzsnd3d_listener_ex()
    }
}

/// The sound system's own methods for the extended 3D listener interface.
impl Snd3DListenerEx for SndSys {
    fn get_velocity(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        SndSys::get_velocity(self, x, y, z);
    }
    fn set_velocity(&self, x: f32, y: f32, z: f32) -> bool {
        SndSys::set_velocity(self, x, y, z)
    }
    fn get_all(&self, out: &mut [f32; 12]) {
        SndSys::get_all(self, out);
    }
    fn set_all(&self, v: [f32; 12]) -> bool {
        SndSys::set_all(self, v)
    }
    fn get_doppler_factor(&self, f: &mut f32) {
        SndSys::get_doppler_factor(self, f);
    }
    fn set_doppler_factor(&self, f: f32) -> bool {
        SndSys::set_doppler_factor(self, f)
    }
    fn get_rolloff_factor(&self, f: &mut f32) {
        SndSys::get_rolloff_factor(self, f);
    }
    fn set_rolloff_factor(&self, f: f32) -> bool {
        SndSys::set_rolloff_factor(self, f)
    }
    fn get_distance_factor(&self, f: &mut f32) {
        SndSys::get_distance_factor(self, f);
    }
    fn set_distance_factor(&self, f: f32) -> bool {
        SndSys::set_distance_factor(self, f)
    }
}

/// As a MessageTarget2Interface, `DoMessage` sends a sound event message that answers SndEventStd to `DoEvent` while a renderer is registered; any other message is not handled (false).
/// `SndEvent` is not a message-server message here (see [`SndSys::init`]), so no message answers the interface and the result is false, the same as a failed the interface lookup.
impl MessageTarget2Interface for SndSys {
    fn do_message(&self, _msg: &MessageRef) -> bool {
        false
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SndSysState>();
    }

    #[test]
    fn default_state_matches_construction() {
        let st = SndSysState::default();
        assert!(st.enabled && st.updates_enabled);
        assert!(!st.init_flag && !st.shutting_down && !st.test_mode && !st.data_dir_set);
        assert_eq!(st.master_volume, 1024);
        assert_eq!((st.enumerating, st.dispatching, st.time_last_call), (0, 0, 0));
        assert!(st.callback_timer.is_none() && st.elapsed_timer.is_none());
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let sys = SndSys::new();
        sys.set_test_mode(true);
        assert!(sys.get_test_mode());
        assert!(sys.set_extension_default_data_source_class_id("wav", 7));
        assert_eq!(sys.get_extension_default_data_source_class_id("wav"), Some(7));
        assert_eq!(sys.get_extension_default_data_source_class_id_mapping_class_id(0), Some(7));
        assert_eq!(sys.get_master_volume(), 1024);
        sys.set_position(1.0, 2.0, 3.0);
        let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
        sys.get_position(&mut x, &mut y, &mut z);
        assert_eq!((x, y, z), (1.0, 2.0, 3.0));
        assert_eq!(sys.get_elapsed_time(), 0);
    }
}

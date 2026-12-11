//! Rules this port keeps:
//! - services live in a priority multimap (equal priorities keep insertion order) plus an ID map that rejects duplicate IDs;
//! - every phase walks a copy of the service list: init phases by descending priority (equal priorities: latest first), shutdown phases by ascending priority, in three bands: `PreApp` (>= -1999999), App (-2999999..=-2000000, the app itself is -2000000) and `PostApp` (<= -3000000);
//! - the tick list is in insertion order. `AddToTick` inserts before the first listed service with a lower tick priority, but it reads the priority through the non-const `GetServiceTickPriority`, whose default returns 0 for every service type, since only the const overload is overridden by a couple of them, so in practice every priority reads as 0;
//! - `OnIdle` ticks with the old tick counter, then every `onIdleInterval` ticks (default 4) calls `OnIdle` on the idle services with the idle counter;
//! - tick and idle dispatches walk a copy of their list: a service removed during a dispatch still gets that dispatch, one added gets the next;
//! - services are called re-entrantly. A service may add itself to the lists from its own Init, and the window manager's modal loop pumps platform events and calls `OnIdle` until its dialog ends, from inside a tick or inside the event handling of `Run` itself. That is why [`Service`] and [`crate::app::FrameworkApp`] take `&self`, and why the event pump is shared: [`Framework::pump_events`] can be called again while `Run` is pumping;
//! - the shutdown phases are never run on this platform: nothing calls them, and the app's pre-framework-shutdown hook is never called either. `main` kills the process once `Main` returns, and `AbortiveQuit` calls `exit`. The phases are kept for whoever shuts down in order.
//!   This port is single-threaded, so there is no critical section and no copy-in-progress flag guarding Add/Remove calls from other threads.

use crate::app::FrameworkApp;
use framework::DynObj;
use framework::Object;
use framework::cast::*;
use framework::class_registry::COM;
use framework::class_registry::COM_SERVICE_ID;
use framework::class_registry::COM_SERVICE_PRIORITY;
use framework::class_registry::FrameworkLookup;
use framework::collections::HashMap;
use framework::object::IID_OBJECT;
use framework::system_service::{SystemService, SystemServiceInterface};
use std::cell::{RefCell, RefMut};
use std::rc::{Rc, Weak};

pub const IID_IGZFRAMEWORK: u32 = 101;
/// The secondary interface (this + 8) the framework answers.
pub const IID_IGZFRAMEWORK_SECONDARY: u32 = 602_566_817;

/// `GetState` values `sInit`/`sRun` set (2 is never used).
pub mod state {
    pub const STARTING: u32 = 0;
    pub const PRE_FRAMEWORK_INIT: u32 = 1;
    pub const PRE_APP_INIT: u32 = 3;
    pub const APP_INIT: u32 = 4;
    pub const POST_APP_INIT: u32 = 5;
    pub const POST_FRAMEWORK_INIT: u32 = 6;
    pub const RUNNING: u32 = 7;
}

/// Lowest priority of the `PreAppInit` band (0xFFE17B81).
pub const PRE_APP_BAND_MIN: i32 = -1_999_999;
/// Highest priority of the `PostAppInit` band (0xFFD23940).
pub const POST_APP_BAND_MAX: i32 = -3_000_000;

/// SystemServiceInterface as the framework calls it.
///
/// The methods take `&self` because the original calls services re-entrantly
/// (see the module notes). A service that has to survive that implements this
/// trait itself, with interior mutability. Everything written against
/// [`SystemServiceInterface`] is held through the `RefCell` adapter below.
pub trait Service {
    fn service_id(&self) -> u32;
    fn set_service_id(&self, id: u32);
    fn service_priority(&self) -> i32;
    fn service_tick_priority(&self) -> i32;
    fn is_service_running(&self) -> bool;
    fn set_service_running(&self, running: bool);
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn on_tick(&self, n: u32) -> bool;
    fn on_idle(&self, n: u32) -> bool;
    /// True while the service cannot be called or read. The framework then
    /// skips it in a dispatch and uses the ID and priority it read earlier.
    fn is_busy(&self) -> bool {
        false
    }
}

/// An [`SystemServiceInterface`] in a `RefCell`. Its methods need `&mut self`, so it
/// cannot be entered again while one of its own calls is running: it reports
/// busy for that time. (The original would call it again; a service for which
/// that matters implements [`Service`] directly.)
impl<T: SystemServiceInterface + ?Sized> Service for RefCell<T> {
    fn service_id(&self) -> u32 {
        self.borrow().service_id()
    }
    fn set_service_id(&self, id: u32) {
        self.borrow_mut().set_service_id(id);
    }
    framework::delegate! { to self.borrow();
        fn service_priority(&self) -> i32;
        fn service_tick_priority(&self) -> i32;
        fn is_service_running(&self) -> bool;
    }
    framework::delegate! { to self.borrow_mut();
        fn set_service_running(&self, running: bool);
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn on_tick(&self, n: u32) -> bool;
        fn on_idle(&self, n: u32) -> bool;
    }
    /// Mutably borrowed: one of its `&mut self` calls is running.
    fn is_busy(&self) -> bool {
        self.try_borrow().is_err()
    }
}

pub type ServiceRef = Rc<dyn Service>;

/// The three hooks the framework calls; the interface's later slots are never called on this platform.
pub trait FrameWorkHooks {
    fn pre_framework_init(&self) {}
    fn pre_app_init(&self) {}
    fn post_app_init(&self) {}
}

/// The framework as the COM registry sees it: a handle that shares the framework's own
/// reference count.
///
/// This is the one place the crate still speaks the untyped object protocol. The registry in
/// the `framework` crate asks its host for an object by interface ID
/// ([`FrameworkLookup`]) and hands the answer to class lookups, so the handle implements
/// [`Object`] for that boundary only. Code that has the framework uses [`Framework`]
/// directly; code that receives a handle reaches it through [`FrameworkHandle::framework`].
pub struct FrameworkHandle {
    framework: Weak<Framework>,
}

impl FrameworkHandle {
    pub fn framework(&self) -> Option<Rc<Framework>> {
        self.framework.upgrade()
    }

    /// The registry-facing lookup: for one of the framework's interface IDs, takes a framework
    /// reference and returns a fresh handle filed under that ID. The framework's two interfaces
    /// have no trait of their own, so the handle is stored as the generic object type.
    fn framework_face(&self, iid: u32) -> Option<DynObj> {
        let fw = self.framework.upgrade()?;
        if !Framework::answers(iid) {
            return None;
        }
        fw.add_ref();
        let h: Rc<dyn Object> = Rc::new(FrameworkHandle { framework: self.framework.clone() });
        Some(h as framework::DynObj)
    }
}

/// Boundary shim for the COM registry (see [`FrameworkHandle`]); remove it together with the
/// registry's untyped host callback.
impl Object for FrameworkHandle {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.framework_face(iid)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.framework.upgrade().map_or(0, |fw| fw.add_ref()),
            framework::refcount::Op::Release => self.framework.upgrade().map_or(0, |fw| fw.release()),
            framework::refcount::Op::Get => self.framework.upgrade().map_or(0, |fw| fw.ref_count()),
        }
    }
}

/// COM's own system-service face (ID 0xA3CD8DB3, priority 10000000): its
/// Init/Shutdown just return true.
struct ComService(SystemService);

impl SystemServiceInterface for ComService {
    fn service_id(&self) -> u32 {
        self.0.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.0.set_service_id(id);
    }
    framework::delegate! { to self.0;
        fn service_priority(&self) -> i32;
        fn service_tick_priority(&self) -> i32;
        fn is_service_running(&self) -> bool;
    }
    fn set_service_running(&mut self, running: bool) {
        self.0.set_service_running(running);
    }
}

/// A node of the priority multimap (fe0), with the ID `AddSystemService` read.
struct Registered {
    priority: i32,
    id: u32,
    service: ServiceRef,
}

/// A node of the tick list (f150), with the ID `AddToTick` read (`None` when
/// the service was busy and is not registered: it is then known by identity).
struct Ticking {
    id: Option<u32>,
    service: ServiceRef,
}

/// The platform half of `run`: pump and dispatch the pending events; returns false when the system is locked, and that turn of the loop does not idle.
/// Shared and `Fn`: a modal loop started from inside one of the events pumps again while `run` is still inside its own pump. A pump with state keeps it in cells.
pub type EventPump = Rc<dyn Fn(&Framework) -> bool>;

/// Callback told the ID of a removed system service.
type RemoveServiceHook = Rc<dyn Fn(u32)>;

/// Interface ID of an output stream.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZOSTREAM: u32 = -988_081_717i32 as u32;
/// Interface ID of an input stream.
pub const IID_IGZISTREAM: u32 = 85_660_093;

/// Which way a standard stream carries bytes. The output slots (`StdOut`, `StdErr`) only take
/// output streams and the input slot (`StdIn`) only takes an input stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamDirection {
    Output,
    Input,
}

impl StreamDirection {
    /// The interface ID a stream of this direction is known by in the framework's `GetStream` /
    /// `SetStream` calls.
    pub const fn iid(self) -> u32 {
        match self {
            StreamDirection::Output => IID_IGZOSTREAM,
            StreamDirection::Input => IID_IGZISTREAM,
        }
    }
}

/// A stream or debug stream the framework holds. The framework never reads or writes one; it
/// only keeps it in a slot and checks its direction against the slot.
pub trait Stream {
    fn direction(&self) -> StreamDirection;

    /// Whether the stream may be handed out under `iid`: the generic object ID, or the ID of
    /// its own direction.
    fn answers(&self, iid: u32) -> bool {
        iid == IID_OBJECT || iid == self.direction().iid()
    }
}

/// The do-nothing stream `StdOut`, `StdErr` and `StdIn` create when none is set.
pub struct NullStream {
    input: bool,
}

impl NullStream {
    pub fn is_input(&self) -> bool {
        self.input
    }
}

impl Stream for NullStream {
    fn direction(&self) -> StreamDirection {
        if self.input { StreamDirection::Input } else { StreamDirection::Output }
    }
}

/// A shared stream held by the framework; the `Rc` is its reference count.
pub type StreamRef = Rc<dyn Stream>;

thread_local! {
    /// Per-thread record of the framework most recently installed (see [`current`]).
    static FRAMEWORK: RefCell<Weak<Framework>> = const { RefCell::new(Weak::new()) };
}

/// `[[NSBundle mainBundle] bundlePath]` (`ASLCocoa_GetAppBundlePath`, which
/// `GetCurrentAppPath` returns): the `.app` around the executable, or the
/// executable's directory when it is not in a bundle.
pub fn app_bundle_path() -> String {
    let Ok(exe) = std::env::current_exe() else { return String::new() };
    let dir = exe.parent().map_or_default(std::path::Path::to_path_buf);
    if dir.ends_with("Contents/MacOS")
        && let Some(app) = dir.parent().and_then(|c| c.parent())
        && app.extension().is_some_and(|e| e == "app")
    {
        return app.to_string_lossy().into_owned();
    }
    dir.to_string_lossy().into_owned()
}

/// The plain-data state of [`Framework`].
#[derive(Clone, Copy)]
struct FwState {
    /// fc0.
    ref_count: u32,
    tick_enabled: bool,
    on_idle_interval: u32,
    tick_count: u32,
    idle_count: u32,
    state: u32,
    quit: bool,
    exit_code: i32,
    /// mnReturnCode.
    return_code: i32,
    /// Where the install flag is stored during init. `IsInstall` reads it back.
    install_argument: bool,
    debug_level: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<FwState>();
};

pub struct Framework {
    this: Weak<Framework>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<FwState>,
    /// Embedded COM (`GetCOMObject`).
    com: RefCell<COM>,
    com_service: ServiceRef,
    /// mpApp, as the app and as its system-service face.
    app: RefCell<Option<(Rc<dyn FrameworkApp>, ServiceRef)>>,
    /// fe0: `std::multimap`<priority, service>, ascending.
    services: RefCell<Vec<Registered>>,
    /// ff8: service ID -> service.
    by_id: RefCell<HashMap<u32, ServiceRef>>,
    /// Told the ID `RemoveSystemService` erased from ff8 (see [`Framework::set_on_remove_service`]).
    on_remove_service: RefCell<Option<RemoveServiceHook>>,
    /// f150 / f120.
    tick: RefCell<Vec<Ticking>>,
    idle: RefCell<Vec<ServiceRef>>,
    /// fc8.
    hooks: RefCell<Vec<Rc<dyn FrameWorkHooks>>>,
    event_pump: RefCell<Option<EventPump>>,
    /// The platform half of Run's prologue (see [`Framework::set_run_show_cursor`]).
    run_show_cursor: RefCell<Option<Rc<dyn Fn()>>>,
    command_line: RefCell<Vec<String>>,
    /// The debug stream, stored as is by `SetDebugStream` with no reference added.
    debug_stream: RefCell<Option<StreamRef>>,
    /// stdout, stderr, and stdin, in that order.
    streams: RefCell<[Option<StreamRef>; 3]>,
    /// What `GetCurrentAppPath` returns to `RealInit`.
    app_path: RefCell<Option<String>>,
}

impl Framework {
    /// `new Framework` + `sSetFrameWork`.
    pub fn new() -> Rc<Framework> {
        let fw = Rc::new_cyclic(|this| Framework {
            this: this.clone(),
            st: RefCell::new(FwState {
                ref_count: 2,
                tick_enabled: false,
                on_idle_interval: 4,
                tick_count: 0,
                idle_count: 0,
                state: state::STARTING,
                quit: false,
                exit_code: 0,
                return_code: 0,
                install_argument: false,
                debug_level: 2,
            }),
            // sSetFrameWork adds two references (mpFrameWork and mpSavedFrameWork).
            com: RefCell::new(COM::new()),
            com_service: Rc::new(RefCell::new(ComService(SystemService::new(COM_SERVICE_ID, COM_SERVICE_PRIORITY)))),
            app: RefCell::new(None),
            services: RefCell::new(Vec::new()),
            by_id: RefCell::new(HashMap::default()),
            on_remove_service: RefCell::new(None),
            tick: RefCell::new(Vec::new()),
            idle: RefCell::new(Vec::new()),
            hooks: RefCell::new(Vec::new()),
            event_pump: RefCell::new(None),
            run_show_cursor: RefCell::new(None),
            // The constructor builds its command line from "X".
            command_line: RefCell::new(vec!["X".to_string()]),
            debug_stream: RefCell::new(None),
            streams: RefCell::new([None, None, None]),
            app_path: RefCell::new(None),
        });
        FRAMEWORK.with(|m| *m.borrow_mut() = Rc::downgrade(&fw));
        fw
    }

    /// The framework most recently stored on this thread; the window manager's modal loop calls `OnIdle` on it.
    pub fn current() -> Option<Rc<Framework>> {
        FRAMEWORK.with(|m| m.borrow().upgrade())
    }

    /// The path `RealInit` hands the COM directors, in place of the bundle path
    /// (a test stand-in for `ASLCocoa_GetAppBundlePath`).
    pub fn set_app_path(&self, path: &str) {
        *self.app_path.borrow_mut() = Some(path.to_string());
    }

    /// Whether `iid` is one of the framework's interface IDs.
    pub fn answers(iid: u32) -> bool {
        iid == IID_OBJECT || iid == IID_IGZFRAMEWORK || iid == IID_IGZFRAMEWORK_SECONDARY
    }

    /// A handle on the framework for one of its interface IDs, taking a framework reference;
    /// `None` for any other ID. Only the COM registry needs this (see [`FrameworkHandle`]).
    pub fn query_interface(&self, iid: u32) -> Option<FrameworkHandle> {
        if !Self::answers(iid) {
            return None;
        }
        self.add_ref();
        Some(FrameworkHandle { framework: self.this.clone() })
    }

    /// `AddRef`.
    pub fn add_ref(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        st.ref_count = st.ref_count.wrapping_add(1);
        st.ref_count
    }

    /// `Release`: the count never drops below 1 (nothing is deleted); from there
    /// on it returns 0.
    pub fn release(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        if st.ref_count < 2 {
            return 0;
        }
        st.ref_count -= 1;
        st.ref_count
    }

    pub fn ref_count(&self) -> u32 {
        self.st.borrow().ref_count
    }

    /// `GetCOMObject`.
    pub fn com(&self) -> RefMut<'_, COM> {
        self.com.borrow_mut()
    }

    /// `GetCOMObject` for a lookup (`GetClassObject`, CreateGuid): a shared borrow, so a class
    /// factory that itself calls `GetClassObject` (NetworkManager's constructor reads its
    /// rules through `GetResourceAsFile`'s DBSerialRecordAsFile) nests as in the
    /// original, where COM is a plain pointer.
    pub fn com_ref(&self) -> std::cell::Ref<'_, COM> {
        self.com.borrow()
    }

    /// `sSetApplication`.
    pub fn set_application<A: FrameworkApp + 'static>(&self, app: Rc<A>) {
        let as_app: Rc<dyn FrameworkApp> = app.clone();
        let as_service: ServiceRef = app;
        let previous = self.app.borrow_mut().replace((as_app, as_service));
        drop(previous);
    }

    /// `Application`.
    pub fn application(&self) -> Option<Rc<dyn FrameworkApp>> {
        self.app.borrow().as_ref().map(|(a, _)| a.clone())
    }

    fn app_service(&self) -> Option<ServiceRef> {
        self.app.borrow().as_ref().map(|(_, s)| s.clone())
    }

    pub fn state(&self) -> u32 {
        self.st.borrow().state
    }

    /// `IsInstall` reads a byte nothing writes (sInit stores its flag elsewhere):
    /// always false.
    pub fn is_install(&self) -> bool {
        false
    }

    /// The flag `sInit` received.
    pub fn install_argument(&self) -> bool {
        self.st.borrow().install_argument
    }

    /// `CommandLine`: `["X"]` until `sInit` stores the real one.
    pub fn command_line(&self) -> Vec<String> {
        self.command_line.borrow().clone()
    }

    pub fn debug_level(&self) -> i32 {
        self.st.borrow().debug_level
    }

    /// `SetDebugLevel`. The original also hands "`GZFRAMEWORK_DEBUG_LEVEL`" to
    /// `SetEnvironmentVariable`, but the `setenv` the original game links is its
    /// own stub that only returns 1: the environment does not change.
    pub fn set_debug_level(&self, level: i32) {
        self.st.borrow_mut().debug_level = level;
    }

    // ---- debug and standard streams --------------------------------------

    /// `GetDebugStream`; `DefaultDebugStream` and `DebugStream` return the same.
    pub fn get_debug_stream(&self) -> Option<StreamRef> {
        self.debug_stream.borrow().clone()
    }

    pub fn default_debug_stream(&self) -> Option<StreamRef> {
        self.get_debug_stream()
    }

    pub fn debug_stream(&self) -> Option<StreamRef> {
        self.get_debug_stream()
    }

    /// `SetDebugStream`: stores the pointer, without `AddRef` or Release.
    pub fn set_debug_stream(&self, stream: Option<StreamRef>) {
        *self.debug_stream.borrow_mut() = stream;
    }

    /// `StdOut`/`StdErr`/`StdIn`: the stream set for the slot, or a new
    /// NullOStream/NullIStream (one reference, kept by the framework).
    fn std_stream(&self, which: usize) -> StreamRef {
        let mut streams = self.streams.borrow_mut();
        streams[which]
            .get_or_insert_with(|| {
                // the framework's reference (`new` + AddRef) is the `Rc` it keeps
                Rc::new(NullStream { input: which == 2 })
            })
            .clone()
    }

    pub fn std_out(&self) -> StreamRef {
        self.std_stream(0)
    }

    pub fn std_err(&self) -> StreamRef {
        self.std_stream(1)
    }

    pub fn std_in(&self) -> StreamRef {
        self.std_stream(2)
    }

    /// `GetStream(which, iid, out)`: 0 stdout, 1 stderr, 2 stdin (created when
    /// missing), asked for `iid` (its interface lookup adds the reference the caller
    /// gets). Any other `which` fails.
    pub fn get_stream(&self, which: i32, iid: u32) -> Option<StreamRef> {
        if !(0..3).contains(&which) {
            return None;
        }
        let s = self.std_stream(which.wrap::<usize>());
        s.answers(iid).then_some(s)
    }

    /// `SetStream(which, obj)`: releases the stream in the slot, then keeps `obj`
    /// when it answers OStream (0, 1) or IStream (2); a refusal leaves
    /// the slot empty and returns false. `None` empties the slot and returns
    /// true. Any other `which` fails and changes nothing.
    pub fn set_stream(&self, which: i32, obj: Option<StreamRef>) -> bool {
        if !(0..3).contains(&which) {
            return false;
        }
        // Dropping the slot's previous stream releases the framework's reference to it.
        self.streams.borrow_mut()[which.wrap::<usize>()] = None;
        let Some(obj) = obj else { return true };
        let wanted = if which == 2 { StreamDirection::Input } else { StreamDirection::Output };
        if obj.direction() != wanted {
            return false;
        }
        self.streams.borrow_mut()[which.wrap::<usize>()] = Some(obj);
        true
    }

    // ---- services --------------------------------------------------------

    /// `GetServiceID()` now, or the ID read earlier when the service is busy.
    fn id_of(&self, service: &ServiceRef) -> Option<u32> {
        if !service.is_busy() {
            return Some(service.service_id());
        }
        let registered = self.services.borrow().iter().find(|r| Rc::ptr_eq(&r.service, service)).map(|r| r.id);
        registered.or_else(|| self.tick.borrow().iter().find(|t| Rc::ptr_eq(&t.service, service)).and_then(|t| t.id))
    }

    /// `AddSystemService`: rejects an ID already registered; equal priorities
    /// keep insertion order. (A busy service cannot be read, so it is rejected.)
    pub fn add_system_service(&self, service: ServiceRef) -> bool {
        if service.is_busy() {
            return false;
        }
        let (priority, id) = (service.service_priority(), service.service_id());
        if self.by_id.borrow().contains_key(&id) {
            return false;
        }
        let mut services = self.services.borrow_mut();
        let at = services.partition_point(|r| r.priority <= priority);
        services.insert(at, Registered { priority, id, service: service.clone() });
        self.by_id.borrow_mut().insert(id, service);
        true
    }

    /// `RemoveSystemService`: drops the service from the idle and tick lists,
    /// the priority map and the ID map. Always succeeds; does not shut it down.
    pub fn remove_system_service(&self, service: &ServiceRef) -> bool {
        self.remove_from_on_idle(service);
        self.remove_from_tick(service);
        let mut services = self.services.borrow_mut();
        if let Some(i) = services.iter().position(|r| Rc::ptr_eq(&r.service, service)) {
            services.remove(i);
        }
        drop(services);
        let removed = {
            let mut by_id = self.by_id.borrow_mut();
            // order-free: a service is in `by_id` at most once (it is keyed by its own service ID, and a taken ID is rejected), so the first match is the only one. The lookup walks the map to the same entry a lookup by ID would reach.
            let id = by_id.iter().find(|(_, s)| Rc::ptr_eq(s, service)).map(|(id, _)| *id);
            id.and_then(|id| by_id.remove(&id).map(|s| (id, s)))
        };
        if let Some((id, svc)) = removed {
            // After the borrows: the observer drops the faces of `id`, whose destructors may call
            // back into the framework.
            let hook = self.on_remove_service.borrow().clone();
            if let Some(h) = hook {
                h(id);
            }
            drop(svc);
        }
        true
    }

    /// Installs the callback told the service ID that [`Framework::remove_system_service`] erased from the ID map (`None` means no callback). The game context keeps the query-interface half of that map (the faces each service answers, see `av_core::Context::service`): once the ID is gone, lookups by ID no longer find the service, so the context drops it too.
    pub fn set_on_remove_service(&self, f: Option<Rc<dyn Fn(u32)>>) {
        let old = self.on_remove_service.replace(f);
        drop(old);
    }

    /// `GetSystemService(id, ...)`: lookup by service ID.
    pub fn get_system_service(&self, id: u32) -> Option<ServiceRef> {
        self.by_id.borrow().get(&id).cloned()
    }

    /// `MakeSystemServiceListCopy`: the services with the priority they were
    /// registered under, ascending (equal priorities: insertion order) or the
    /// exact reverse.
    fn service_list_copy(&self, ascending: bool) -> Vec<(i32, ServiceRef)> {
        let services = self.services.borrow();
        let entry = |r: &Registered| (r.priority, r.service.clone());
        if ascending { services.iter().map(entry).collect() } else { services.iter().rev().map(entry).collect() }
    }

    /// Services in descending priority order (equal priorities: latest first),
    /// the order of `EnumSystemServices` and the init phases.
    pub fn services_descending(&self) -> Vec<ServiceRef> {
        self.service_list_copy(false).into_iter().map(|(_, s)| s).collect()
    }

    /// Ascending order (equal priorities: insertion order), for shutdown.
    pub fn services_ascending(&self) -> Vec<ServiceRef> {
        self.service_list_copy(true).into_iter().map(|(_, s)| s).collect()
    }

    /// `EnumSystemServices`.
    pub fn enum_system_services(&self, mut f: impl FnMut(&ServiceRef)) -> bool {
        for s in self.services_descending() {
            f(&s);
        }
        true
    }

    // ---- hooks -----------------------------------------------------------

    pub fn add_hook(&self, hook: Rc<dyn FrameWorkHooks>) -> bool {
        let mut hooks = self.hooks.borrow_mut();
        if hooks.iter().any(|h| Rc::ptr_eq(h, &hook)) {
            return false;
        }
        hooks.push(hook);
        true
    }

    pub fn remove_hook(&self, hook: &Rc<dyn FrameWorkHooks>) -> bool {
        let mut hooks = self.hooks.borrow_mut();
        match hooks.iter().position(|h| Rc::ptr_eq(h, hook)) {
            Some(i) => {
                hooks.remove(i);
                true
            }
            None => false,
        }
    }

    fn hooks_copy(&self) -> Vec<Rc<dyn FrameWorkHooks>> {
        self.hooks.borrow().clone()
    }

    pub fn hook_pre_framework_init(&self) -> bool {
        self.hooks_copy().iter().for_each(|h| h.pre_framework_init());
        true
    }

    pub fn hook_pre_app_init(&self) -> bool {
        self.hooks_copy().iter().for_each(|h| h.pre_app_init());
        true
    }

    pub fn hook_post_app_init(&self) -> bool {
        self.hooks_copy().iter().for_each(|h| h.post_app_init());
        true
    }

    // ---- tick / idle -----------------------------------------------------

    /// `AddToTick`: appends unless a service with the same ID is listed (then it
    /// reports success without adding).
    pub fn add_to_tick(&self, service: ServiceRef) -> bool {
        let id = self.id_of(&service);
        let listed: Vec<(Option<u32>, ServiceRef)> =
            self.tick.borrow().iter().map(|t| (t.id, t.service.clone())).collect();
        for (read_earlier, other) in &listed {
            let other_id = if other.is_busy() { *read_earlier } else { Some(other.service_id()) };
            if Rc::ptr_eq(other, &service) || (id.is_some() && other_id == id) {
                return true;
            }
            // The original inserts here when the new tick priority is greater than
            // this service's; both read 0 (see the module notes), so it never is.
        }
        self.tick.borrow_mut().push(Ticking { id, service });
        true
    }

    /// Exists only in Avenue, read-only: the tick list in order, for the registry census of
    /// crates/av-test/src/census.rs (sc4kit registry-census).
    pub fn census_tick_list(&self) -> Vec<ServiceRef> {
        self.tick.borrow().iter().map(|t| t.service.clone()).collect()
    }

    /// Exists only in Avenue, read-only: the idle list in order (as [`Self::census_tick_list`]).
    pub fn census_idle_list(&self) -> Vec<ServiceRef> {
        self.idle.borrow().clone()
    }

    /// `RemoveFromTick`.
    pub fn remove_from_tick(&self, service: &ServiceRef) -> bool {
        let mut tick = self.tick.borrow_mut();
        match tick.iter().position(|t| Rc::ptr_eq(&t.service, service)) {
            Some(i) => {
                tick.remove(i);
                true
            }
            None => false,
        }
    }

    /// `AddToOnIdle`: FIFO, the same object at most once.
    pub fn add_to_on_idle(&self, service: ServiceRef) -> bool {
        let mut idle = self.idle.borrow_mut();
        if idle.iter().any(|s| Rc::ptr_eq(s, &service)) {
            return false;
        }
        idle.push(service);
        true
    }

    /// `RemoveFromOnIdle`.
    pub fn remove_from_on_idle(&self, service: &ServiceRef) -> bool {
        let mut idle = self.idle.borrow_mut();
        match idle.iter().position(|s| Rc::ptr_eq(s, service)) {
            Some(i) => {
                idle.remove(i);
                true
            }
            None => false,
        }
    }

    pub fn on_idle_interval(&self) -> u32 {
        self.st.borrow().on_idle_interval
    }

    /// `SetOnIdleInterval`: values below 1 become 1.
    pub fn set_on_idle_interval(&self, interval: i32) {
        self.st.borrow_mut().on_idle_interval = interval.max(1).cast_unsigned();
    }

    /// Test-kernel deterministic mode only: moves the tick counter forward to the next multiple of `onIdleInterval`, so the idle services run in the same frame phase after every takeover.
    /// The idle services run only when the tick counter is a multiple of `onIdleInterval`, and the counter counts every frame since boot. The boot's frame count follows the wall clock, so the frame a script's `LoadCity` lands on, modulo the interval (4), changes from run to run: the 24-hour clock then advances 10-40 virtual seconds after the takeover, its day/night message reaches the lot developer a few steps apart, and its shuffle of the buildings draws from the shared random stream before or after the pollution iterator's, which reorders the garbage grid and from there population and funds.
    /// The reference game has the same dependence, so the port keeps it; the harness pins the phase the way it pins the other boot-dependent state at the takeover.
    /// The counter only moves forward, so `OnTick` never sees a tick number twice. With the counter on a multiple, the idle pass of the takeover's own frame runs right after the `OnTick` that loaded the city.
    /// The four phases measured on cities.Kensington (2026-11-18) give m04 pop 7809/7811/7811/7809 against 7813 in both recorded reference runs, so no phase matches the reference; the other differences are other bugs.
    /// Every takeover, the first load and every reload alike, moves the counter to the next multiple of the interval (already on one, it stays), so the idle pass runs in the takeover's own frame and then every `interval` frames.
    pub fn e2e_align_tick_phase(&self) {
        let mut st = self.st.borrow_mut();
        let interval = st.on_idle_interval.max(1);
        let tick = st.tick_count;
        let ahead = (interval - tick % interval) % interval;
        st.tick_count = tick.wrapping_add(ahead);
    }

    /// Exists only in Avenue: the tick counter, for tests.
    pub fn tick_count(&self) -> u32 {
        self.st.borrow().tick_count
    }

    pub fn is_tick_enabled(&self) -> bool {
        self.st.borrow().tick_enabled
    }

    /// `ToggleTick` (only read by the run loop's final idle).
    pub fn toggle_tick(&self, enabled: bool) {
        self.st.borrow_mut().tick_enabled = enabled;
    }

    /// `OnTick(n)`: every tick service gets `n`, in list order.
    pub fn on_tick(&self, n: u32) {
        let services: Vec<ServiceRef> = self.tick.borrow().iter().map(|t| t.service.clone()).collect();
        for s in services {
            if !s.is_busy() {
                s.on_tick(n);
            }
        }
    }

    /// `OnIdle`: `OnTick(tick++)`, then every `onIdleInterval` ticks the idle
    /// services get the incremented idle counter. The tick counter is read
    /// again after the ticks, so an `OnIdle` nested in one of them counts.
    pub fn on_idle(&self) {
        let tick = {
            let mut st = self.st.borrow_mut();
            let tick = st.tick_count;
            st.tick_count = tick.wrapping_add(1);
            tick
        };
        self.on_tick(tick);
        let idle_due = {
            let st = self.st.borrow();
            st.tick_count.is_multiple_of(st.on_idle_interval)
        };
        if idle_due {
            let count = {
                let mut st = self.st.borrow_mut();
                st.idle_count = st.idle_count.wrapping_add(1);
                st.idle_count
            };
            let services = self.idle.borrow().clone();
            for s in services {
                if !s.is_busy() {
                    s.on_idle(count);
                }
            }
        }
    }

    // ---- quit ------------------------------------------------------------

    /// `Quit(code)`: only raises the flag the run loop polls.
    pub fn quit(&self, code: i32) {
        let mut st = self.st.borrow_mut();
        st.quit = true;
        st.exit_code = code;
    }

    pub fn is_quitting(&self) -> bool {
        self.st.borrow().quit
    }

    pub fn exit_code(&self) -> i32 {
        self.st.borrow().exit_code
    }

    /// `AbortiveQuit(code)`: Quit, then exit the process with the code.
    pub fn abortive_quit(&self, code: i32) -> ! {
        self.quit(code);
        std::process::exit(code)
    }

    // ---- init / shutdown phases -----------------------------------------

    /// `GetServicePriority()` now, or the registered one when the service is busy.
    fn priority_of(registered: i32, s: &ServiceRef) -> i32 {
        if s.is_busy() { registered } else { s.service_priority() }
    }

    /// Init, then SetServiceRunning(true) when it succeeded. `None`: not called.
    fn init_service(s: &ServiceRef) -> Option<bool> {
        if s.is_busy() {
            return None;
        }
        let ok = s.init();
        if ok {
            s.set_service_running(true);
        }
        Some(ok)
    }

    /// Shutdown, then SetServiceRunning(false) when it succeeded.
    fn shutdown_service(s: &ServiceRef) -> bool {
        if s.is_busy() {
            return true;
        }
        let ok = s.shutdown();
        if ok {
            s.set_service_running(false);
        }
        ok
    }

    /// `PreAppInit`: registers the app as a service, then initialises services
    /// by descending priority while priority >= -1999999.
    pub fn pre_app_init(&self) -> bool {
        if let Some(app) = self.app_service() {
            self.add_system_service(app);
        }
        for (registered, s) in self.service_list_copy(false) {
            if Self::priority_of(registered, &s) < PRE_APP_BAND_MIN {
                break;
            }
            Self::init_service(&s);
        }
        true
    }

    /// `AppInit`: the -2999999..=-2000000 band. Fails only when the app's own
    /// Init fails (the service that answers the App IID), and stops there.
    pub fn app_init(&self) -> bool {
        let app = self.app_service();
        for (registered, s) in self.service_list_copy(false) {
            let p = Self::priority_of(registered, &s);
            if p > -2_000_000 {
                continue;
            }
            if p < -2_999_999 {
                break;
            }
            if Self::init_service(&s) == Some(false) && app.as_ref().is_some_and(|a| Rc::ptr_eq(a, &s)) {
                return false;
            }
        }
        true
    }

    /// `PostAppInit`: every service with priority <= -3000000.
    pub fn post_app_init(&self) -> bool {
        for (registered, s) in self.service_list_copy(false) {
            if Self::priority_of(registered, &s) <= POST_APP_BAND_MAX {
                Self::init_service(&s);
            }
        }
        true
    }

    /// `PreAppShutdown`: ascending while priority <= -3000000.
    pub fn pre_app_shutdown(&self) -> bool {
        let mut ok = true;
        for (registered, s) in self.service_list_copy(true) {
            if Self::priority_of(registered, &s) > POST_APP_BAND_MAX {
                break;
            }
            ok &= Self::shutdown_service(&s);
        }
        ok
    }

    /// `AppShutdown`: the -2999999..=-2000000 band, ascending.
    pub fn app_shutdown(&self) -> bool {
        let mut ok = true;
        for (registered, s) in self.service_list_copy(true) {
            let p = Self::priority_of(registered, &s);
            if p < -2_999_999 {
                continue;
            }
            if p > -2_000_000 {
                break;
            }
            ok &= Self::shutdown_service(&s);
        }
        ok
    }

    /// `PostAppShutdown`: every service with priority >= -1999999, ascending.
    pub fn post_app_shutdown(&self) -> bool {
        let mut ok = true;
        for (registered, s) in self.service_list_copy(true) {
            if Self::priority_of(registered, &s) >= PRE_APP_BAND_MIN {
                ok &= Self::shutdown_service(&s);
            }
        }
        ok
    }

    // ---- lifecycle -------------------------------------------------------

    /// `sInit(cmdline, isInstall)`.
    pub fn s_init(&self, command_line: &[String], is_install: bool) -> bool {
        self.st.borrow_mut().state = state::STARTING;
        *self.command_line.borrow_mut() = command_line.to_vec();
        self.st.borrow_mut().install_argument = is_install;
        let this = self.this.clone();
        let framework: FrameworkLookup = Rc::new(move |iid| {
            let handle = this.upgrade()?.query_interface(iid)?;
            Some(Box::new(handle) as Box<dyn Object>)
        });
        let app_path = self.app_path.borrow().clone().unwrap_or_else(app_bundle_path);
        let com_ok = self.com.borrow_mut().real_init(framework, &app_path);
        if com_ok {
            self.com_service.set_service_running(true);
        }
        self.add_system_service(self.com_service.clone());
        let Some(app) = self.application() else {
            self.st.borrow_mut().return_code = -1;
            return false;
        };
        app.add_application_services_here(self);
        app.add_com_directors_here(self);
        app.add_dynamic_libraries_here(self);
        self.st.borrow_mut().state = state::PRE_FRAMEWORK_INIT;
        if !app.pre_framework_init() {
            self.com.borrow_mut().real_shutdown();
            self.st.borrow_mut().return_code = -1;
            return false;
        }
        self.hook_pre_framework_init();
        self.st.borrow_mut().state = state::PRE_APP_INIT;
        self.pre_app_init();
        self.hook_pre_app_init();
        self.st.borrow_mut().state = state::APP_INIT;
        if !self.app_init() {
            self.st.borrow_mut().return_code = -1;
            return false;
        }
        self.toggle_tick(true);
        self.st.borrow_mut().state = state::POST_APP_INIT;
        self.post_app_init();
        self.st.borrow_mut().state = state::POST_FRAMEWORK_INIT;
        app.post_framework_init();
        self.hook_post_app_init();
        self.st.borrow().return_code == 0
    }

    /// `sRun`: the app's `Run`, or the framework's `Run` when it returns false.
    pub fn s_run(&self) -> bool {
        let Some(app) = self.application() else { return false };
        self.st.borrow_mut().state = state::RUNNING;
        let ran = app.run(self);
        if !ran {
            self.run();
        }
        self.st.borrow().return_code == 0
    }

    /// `Main`: sInit, sRun when it succeeded; always returns 0 and clears the
    /// return code.
    pub fn main(&self, command_line: &[String], is_install: bool) -> i32 {
        if self.s_init(command_line, is_install) {
            self.s_run();
        }
        self.st.borrow_mut().return_code = 0;
        0
    }

    /// Installs the platform half of `Run` (on the Mac: `SDL_PumpEvents`, then
    /// `SDLHandleEvent` for each pending event, returning
    /// `!MacGlobals::IsSystemLocked()`). Without one the loop only idles.
    pub fn set_event_pump(&self, pump: impl Fn(&Framework) -> bool + 'static) {
        *self.event_pump.borrow_mut() = Some(Rc::new(pump));
    }

    /// One turn of the platform pump: true when the loop may idle. Re-entrant:
    /// a modal loop inside an event handler or a tick calls it again while the
    /// outer turn is still running, as the original calls SDL again.
    pub fn pump_events(&self) -> bool {
        let pump = self.event_pump.borrow().clone();
        pump.is_none_or(|p| p(self))
    }

    /// Installs the platform half of `run`'s prologue: when windowed with a hardware cursor set, it calls `ShowCursor()`. The state and the call live above this crate (`av_lib::mac_cursor`), so the hook makes the test and the call. Without a hook, nothing happens.
    pub fn set_run_show_cursor(&self, f: Option<Rc<dyn Fn()>>) {
        *self.run_show_cursor.borrow_mut() = f;
    }

    /// `Run` with the installed event pump.
    pub fn run(&self) {
        self.run_with(Framework::pump_events);
    }

    /// The loop: until Quit, pump events and idle (the pump returns false when the system is locked, which skips that idle); one last idle when ticking is enabled.
    /// Before the loop, when windowed with a hardware cursor set, `ShowCursor()` is called through the hook installed by [`Framework::set_run_show_cursor`]. Text input is started and stopped around the loop by winit, not here.
    pub fn run_with(&self, mut pump: impl FnMut(&Framework) -> bool) {
        let show = self.run_show_cursor.borrow().clone();
        if let Some(show) = show {
            show();
        }
        while !self.st.borrow().quit {
            if pump(self) {
                self.on_idle();
            }
        }
        if self.st.borrow().tick_enabled {
            self.on_idle();
        }
    }

    pub fn return_code(&self) -> i32 {
        self.st.borrow().return_code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Rc<RefCell<Vec<&'static str>>>;

    /// A tick service that loads a city (the takeover's phase pin) at the given tick numbers, as the Lua script server does from its `OnTick`.
    struct Loader {
        base: SystemService,
        fw: Weak<Framework>,
        at: Vec<u32>,
        log: Log,
    }

    impl SystemServiceInterface for Loader {
        fn service_id(&self) -> u32 {
            self.base.service_id()
        }
        fn set_service_id(&mut self, id: u32) {
            self.base.set_service_id(id);
        }
        framework::delegate! { to self.base;
            fn service_priority(&self) -> i32;
            fn service_tick_priority(&self) -> i32;
            fn is_service_running(&self) -> bool;
        }
        fn set_service_running(&mut self, running: bool) {
            self.base.set_service_running(running);
        }
        fn on_tick(&mut self, n: u32) -> bool {
            self.log.borrow_mut().push("tick");
            if self.at.contains(&n) {
                self.log.borrow_mut().push("takeover");
                self.fw.upgrade().expect("framework alive").e2e_align_tick_phase();
            }
            true
        }
    }

    /// An idle service standing in for the 24-hour clock.
    struct Clock {
        base: SystemService,
        log: Log,
    }

    impl SystemServiceInterface for Clock {
        fn service_id(&self) -> u32 {
            self.base.service_id()
        }
        fn set_service_id(&mut self, id: u32) {
            self.base.set_service_id(id);
        }
        framework::delegate! { to self.base;
            fn service_priority(&self) -> i32;
            fn service_tick_priority(&self) -> i32;
            fn is_service_running(&self) -> bool;
        }
        fn set_service_running(&mut self, running: bool) {
            self.base.set_service_running(running);
        }
        fn on_idle(&mut self, _n: u32) -> bool {
            self.log.borrow_mut().push("idle clock");
            true
        }
    }

    /// For each takeover in the log, the frames after it (0 = the takeover's own frame) on which the clock's idle pass ran, up to the next takeover.
    fn idle_frames_per_takeover(log: &[&str]) -> Vec<Vec<u32>> {
        let mut out: Vec<Vec<u32>> = Vec::new();
        let mut frame = 0;
        for s in log {
            match *s {
                "takeover" => {
                    out.push(Vec::new());
                    frame = 0;
                }
                "tick" => frame += 1,
                "idle clock" => {
                    if let Some(last) = out.last_mut() {
                        last.push(frame);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Every takeover, the first load and every reload alike, puts the clock's first idle call in the takeover's own frame and then every 4 frames, whatever the boot length and the frames between the loads.
    #[test]
    fn after_every_takeover_the_clocks_first_idle_call_falls_on_frame_0() {
        for boot in 0..8u32 {
            for gap in 5..13u32 {
                let log: Log = Rc::default();
                let fw = Framework::new();
                let first = boot + 10;
                let reload = first + gap;
                let loader: ServiceRef = Rc::new(RefCell::new(Loader {
                    base: SystemService::new(1, 0),
                    fw: Rc::downgrade(&fw),
                    at: vec![first, reload],
                    log: log.clone(),
                }));
                let clock: ServiceRef =
                    Rc::new(RefCell::new(Clock { base: SystemService::new(2, 0), log: log.clone() }));
                assert!(fw.add_to_tick(loader));
                assert!(fw.add_to_on_idle(clock));
                let mut ticks_seen = 0u32;
                while log.borrow().iter().filter(|s| **s == "takeover").count() < 2 || ticks_seen < reload + 10 {
                    fw.on_idle();
                    ticks_seen += 1;
                    assert!(ticks_seen < 200, "boot {boot} gap {gap}: both loads ran");
                }
                for _ in 0..9 {
                    fw.on_idle();
                }
                let frames = idle_frames_per_takeover(&log.borrow());
                assert_eq!(frames.len(), 2, "boot {boot} gap {gap}: two takeovers");
                assert_eq!(
                    frames[0].first(),
                    Some(&0),
                    "boot {boot} gap {gap}: first load keeps its phase: {frames:?}"
                );
                assert_eq!(frames[1][..3], [0, 4, 8], "boot {boot} gap {gap}: reload idles on frame 0: {frames:?}");
            }
        }
    }

    /// The pin only moves the counter forward, on every call, to the next multiple of the interval.
    #[test]
    fn every_takeover_moves_the_counter_forward_to_a_multiple_of_the_interval() {
        let fw = Framework::new();
        for _ in 0..8 {
            fw.on_idle();
        }
        fw.e2e_align_tick_phase();
        assert_eq!(fw.tick_count(), 8, "first load: already on a multiple");
        fw.e2e_align_tick_phase();
        assert_eq!(fw.tick_count(), 8, "second load: 8 stays");
        fw.on_idle();
        fw.e2e_align_tick_phase();
        assert_eq!(fw.tick_count(), 12, "third load: 9 moves to 12");
        fw.e2e_align_tick_phase();
        assert_eq!(fw.tick_count(), 12, "12 stays");
        fw.set_on_idle_interval(1);
        fw.e2e_align_tick_phase();
        assert_eq!(fw.tick_count(), 12, "interval 1: every frame idles, nothing moves");
    }
}

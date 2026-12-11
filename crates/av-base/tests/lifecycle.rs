// Lifecycle and service rules of the framework, with services written against `SystemServiceInterface` (held by the framework in a `RefCell`). The order and constants mirror the frame loop.
use av_base::app::{APP_SERVICE_PRIORITY, AppBase, AppMut};
use av_base::framework::{FrameWorkHooks, Framework, FrameworkHandle, ServiceRef, state};
use framework::class_registry::CLSID_GZFRAMEWORK;
use framework::object::IID_OBJECT;
use framework::system_service::{SystemService, SystemServiceInterface};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

type Log = Rc<RefCell<Vec<String>>>;

struct Svc {
    base: SystemService,
    log: Log,
    name: &'static str,
    init_ok: bool,
}

impl Svc {
    fn new(log: &Log, name: &'static str, id: u32, priority: i32) -> Rc<RefCell<Svc>> {
        Rc::new(RefCell::new(Svc { base: SystemService::new(id, priority), log: log.clone(), name, init_ok: true }))
    }
}

impl SystemServiceInterface for Svc {
    fn service_id(&self) -> u32 {
        self.base.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.set_service_running(r);
    }
    fn init(&mut self) -> bool {
        self.log.borrow_mut().push(format!("init {}", self.name));
        self.init_ok
    }
    fn shutdown(&mut self) -> bool {
        self.log.borrow_mut().push(format!("shutdown {}", self.name));
        true
    }
    fn on_tick(&mut self, n: u32) -> bool {
        self.log.borrow_mut().push(format!("tick {} {n}", self.name));
        true
    }
    fn on_idle(&mut self, n: u32) -> bool {
        self.log.borrow_mut().push(format!("idle {} {n}", self.name));
        true
    }
}

struct App {
    base: AppBase,
    log: Log,
    services: Vec<ServiceRef>,
    pre_ok: bool,
    init_ok: bool,
}

impl SystemServiceInterface for App {
    fn service_id(&self) -> u32 {
        self.base.service.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.service.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.service.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.service.set_service_running(r);
    }
    fn init(&mut self) -> bool {
        self.log.borrow_mut().push("init app".into());
        self.init_ok
    }
}

impl AppMut for App {
    fn module_name(&self) -> &str {
        &self.base.module_name
    }
    fn pre_framework_init(&mut self) -> bool {
        self.log.borrow_mut().push("PreFrameWorkInit".into());
        self.pre_ok
    }
    fn post_framework_init(&mut self) -> bool {
        self.log.borrow_mut().push("PostFrameWorkInit".into());
        true
    }
    fn add_application_services_here(&mut self, fw: &Framework) {
        self.log.borrow_mut().push("AddApplicationServicesHere".into());
        for s in &self.services {
            fw.add_system_service(s.clone());
        }
    }
    fn add_com_directors_here(&mut self, _fw: &Framework) {
        self.log.borrow_mut().push("AddCOMDirectorsHere".into());
    }
    fn add_dynamic_libraries_here(&mut self, _fw: &Framework) {
        self.log.borrow_mut().push("AddDynamicLibrariesHere".into());
    }
    fn run(&mut self, fw: &Framework) -> bool {
        fw.quit(3);
        true
    }
}

struct Hooks(Log);
impl FrameWorkHooks for Hooks {
    fn pre_framework_init(&self) {
        self.0.borrow_mut().push("hook PreFrameWorkInit".into());
    }
    fn pre_app_init(&self) {
        self.0.borrow_mut().push("hook PreAppInit".into());
    }
    fn post_app_init(&self) {
        self.0.borrow_mut().push("hook PostAppInit".into());
    }
}

fn setup(pre_ok: bool, app_init_ok: bool) -> (Rc<Framework>, Log) {
    let log: Log = Rc::default();
    let services: Vec<ServiceRef> = vec![
        Svc::new(&log, "high", 10, 5_000_000),
        Svc::new(&log, "pre", 11, -1_999_999),
        Svc::new(&log, "band", 12, -2_500_000),
        Svc::new(&log, "post", 13, -3_000_000),
    ];
    let fw = Framework::new();
    fw.add_hook(Rc::new(Hooks(log.clone())));
    let app = Rc::new(RefCell::new(App {
        base: AppBase::new("SC4"),
        log: log.clone(),
        services,
        pre_ok,
        init_ok: app_init_ok,
    }));
    fw.set_application(app);
    (fw, log)
}

#[test]
fn s_init_runs_hooks_and_bands_in_original_order() {
    let (fw, log) = setup(true, true);
    assert!(fw.s_init(&["sc4".into()], true));
    assert_eq!(fw.state(), state::POST_FRAMEWORK_INIT);
    assert!(fw.is_tick_enabled());
    assert!(!fw.is_install(), "IsInstall reads a byte sInit never writes");
    assert!(fw.install_argument());
    let got = log.borrow().clone();
    let want = [
        "AddApplicationServicesHere",
        "AddCOMDirectorsHere",
        "AddDynamicLibrariesHere",
        "PreFrameWorkInit",
        "hook PreFrameWorkInit",
        // PreAppInit band (>= -1999999), descending: COM (10000000) is not logged
        "init high",
        "init pre",
        "hook PreAppInit",
        // AppInit band, descending: the app (-2000000) before -2500000
        "init app",
        "init band",
        // PostAppInit band
        "init post",
        "PostFrameWorkInit",
        "hook PostAppInit",
    ];
    assert_eq!(got, want);
    let com = fw.get_system_service(framework::class_registry::COM_SERVICE_ID).unwrap();
    assert!(com.is_service_running());
    assert_eq!(fw.get_system_service(102).unwrap().service_priority(), APP_SERVICE_PRIORITY);
}

#[test]
fn failing_pre_framework_init_or_app_init_aborts() {
    let (fw, log) = setup(false, true);
    assert!(!fw.s_init(&[], false));
    assert_eq!(fw.return_code(), -1);
    assert_eq!(log.borrow().last().unwrap(), "PreFrameWorkInit");
    assert!(!fw.com().is_initialized(), "RealShutdown ran");

    let (fw, log) = setup(true, false);
    assert!(!fw.s_init(&[], false));
    assert_eq!(fw.return_code(), -1);
    assert_eq!(log.borrow().last().unwrap(), "init app", "AppInit stops at the app's failed Init");
    assert_eq!(fw.state(), state::APP_INIT);
}

#[test]
fn main_runs_app_loop_and_always_returns_zero() {
    let (fw, _) = setup(true, true);
    assert_eq!(fw.main(&[], false), 0);
    assert_eq!(fw.state(), state::RUNNING);
    assert!(fw.is_quitting());
    assert_eq!(fw.exit_code(), 3);
    assert_eq!(fw.return_code(), 0);
}

#[test]
fn shutdown_bands_walk_ascending() {
    let (fw, log) = setup(true, true);
    fw.s_init(&[], false);
    log.borrow_mut().clear();
    fw.pre_app_shutdown();
    fw.app_shutdown();
    fw.post_app_shutdown();
    assert_eq!(*log.borrow(), ["shutdown post", "shutdown band", "shutdown pre", "shutdown high"]);
}

#[test]
fn services_reject_duplicate_ids_and_keep_insertion_order_per_priority() {
    let log: Log = Rc::default();
    let fw = Framework::new();
    let a: ServiceRef = Svc::new(&log, "a", 1, 7);
    let b: ServiceRef = Svc::new(&log, "b", 2, 7);
    let c: ServiceRef = Svc::new(&log, "c", 3, 9);
    assert!(fw.add_system_service(a.clone()));
    assert!(fw.add_system_service(b.clone()));
    assert!(fw.add_system_service(c.clone()));
    assert!(!fw.add_system_service(Svc::new(&log, "dup", 2, 1)));
    let asc: Vec<u32> = fw.services_ascending().iter().map(|s| s.service_id()).collect();
    assert_eq!(asc, [1, 2, 3]);
    let desc: Vec<u32> = fw.services_descending().iter().map(|s| s.service_id()).collect();
    assert_eq!(desc, [3, 2, 1]);
    assert!(fw.remove_system_service(&b));
    assert!(fw.get_system_service(2).is_none());
    assert!(fw.remove_system_service(&b), "RemoveSystemService always returns 1");
}

/// Behaviour: `RemoveSystemService` erases the service from the ID map that `GetSystemService` reads, and the observer of that map (the game context's faces) hears the ID once; removing a service that is not registered erases nothing and tells nobody.
/// The hash-map walk erases the node whose value is the service, so `GetSystemService` then misses its ID.
#[test]
fn remove_system_service_tells_the_observer_the_erased_id() {
    let log: Log = Rc::default();
    let fw = Framework::new();
    let heard: Rc<RefCell<Vec<u32>>> = Rc::default();
    let h = heard.clone();
    fw.set_on_remove_service(Some(Rc::new(move |id| h.borrow_mut().push(id))));
    let a: ServiceRef = Svc::new(&log, "a", 0x10, 7);
    let stranger: ServiceRef = Svc::new(&log, "x", 0x11, 7);
    assert!(fw.add_system_service(a.clone()));
    assert!(fw.remove_system_service(&stranger));
    assert!(heard.borrow().is_empty(), "nothing erased, nothing told");
    assert!(fw.remove_system_service(&a));
    assert_eq!(*heard.borrow(), [0x10]);
    assert!(fw.remove_system_service(&a));
    assert_eq!(*heard.borrow(), [0x10], "a second removal erases nothing");
}

#[test]
fn tick_list_is_insertion_order_and_idle_runs_every_interval() {
    let log: Log = Rc::default();
    let fw = Framework::new();
    // Tick priorities are ignored: the framework reads a slot that returns 0.
    let low: ServiceRef = Rc::new(RefCell::new(Svc {
        base: SystemService::with_tick_priority(1, 0, -100),
        log: log.clone(),
        name: "low",
        init_ok: true,
    }));
    let high: ServiceRef = Rc::new(RefCell::new(Svc {
        base: SystemService::with_tick_priority(2, 0, 100),
        log: log.clone(),
        name: "high",
        init_ok: true,
    }));
    assert!(fw.add_to_tick(low.clone()));
    assert!(fw.add_to_tick(high.clone()));
    assert!(fw.add_to_tick(low.clone()), "same ID: reported as added, not inserted");
    assert!(fw.add_to_on_idle(high.clone()));
    assert!(!fw.add_to_on_idle(high.clone()));
    for _ in 0..4 {
        fw.on_idle();
    }
    assert_eq!(
        *log.borrow(),
        [
            "tick low 0",
            "tick high 0",
            "tick low 1",
            "tick high 1",
            "tick low 2",
            "tick high 2",
            "tick low 3",
            "tick high 3",
            "idle high 1",
        ]
    );
    fw.set_on_idle_interval(0);
    assert_eq!(fw.on_idle_interval(), 1);
    assert!(fw.remove_from_tick(&low));
    assert!(!fw.remove_from_tick(&low));
}

#[test]
fn framework_answers_its_iids_and_clsid_1000_through_gzcom() {
    let (fw, _) = setup(true, true);
    assert!(fw.query_interface(101).is_some());
    assert!(fw.query_interface(602_566_817).is_some());
    assert!(fw.query_interface(5).is_none());
    fw.s_init(&[], false);
    let obj: Rc<dyn framework::Object> =
        Rc::from(fw.com().get_class_object(CLSID_GZFRAMEWORK, IID_OBJECT).expect("framework via CLSID 1000"));
    assert!(obj.clone().by_id(101).is_some());
    let h = obj.clone().by_id(1).unwrap();
    let any: &dyn std::any::Any = &*h;
    let handle = any.downcast_ref::<FrameworkHandle>().unwrap();
    assert!(Rc::ptr_eq(&handle.framework().unwrap(), &fw));
    assert!(obj.clone().by_id(5).is_none());
}

/// A service that calls the framework back from inside its own calls.
struct Caller {
    base: SystemService,
    log: Log,
    name: &'static str,
    fw: Weak<Framework>,
    me: Weak<RefCell<Caller>>,
    /// Added to the tick list from `on_tick(0)`.
    friend: Option<ServiceRef>,
    add_self_in_init: bool,
    nested_idle_at: Option<u32>,
    quit_at: Option<u32>,
}

impl Caller {
    fn new(fw: &Rc<Framework>, log: &Log, name: &'static str, id: u32) -> Rc<RefCell<Caller>> {
        Rc::new_cyclic(|me| {
            RefCell::new(Caller {
                base: SystemService::new(id, 100),
                log: log.clone(),
                name,
                fw: Rc::downgrade(fw),
                me: me.clone(),
                friend: None,
                add_self_in_init: false,
                nested_idle_at: None,
                quit_at: None,
            })
        })
    }
}

impl SystemServiceInterface for Caller {
    fn service_id(&self) -> u32 {
        self.base.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.set_service_running(r);
    }
    fn init(&mut self) -> bool {
        self.log.borrow_mut().push(format!("init {}", self.name));
        if self.add_self_in_init {
            let (fw, me) = (self.fw.upgrade().unwrap(), self.me.upgrade().unwrap());
            assert!(fw.add_to_tick(me.clone()), "the original lets a service add itself from its own Init");
            assert!(fw.add_to_tick(me.clone()), "already listed: reported as added");
            assert!(fw.add_to_on_idle(me));
        }
        true
    }
    fn on_tick(&mut self, n: u32) -> bool {
        self.log.borrow_mut().push(format!("tick {} {n}", self.name));
        let fw = self.fw.upgrade().unwrap();
        if n == 0
            && let Some(friend) = self.friend.take()
        {
            assert!(fw.add_to_tick(friend));
        }
        if self.nested_idle_at == Some(n) {
            self.log.borrow_mut().push("nested begin".into());
            fw.on_idle();
            self.log.borrow_mut().push("nested end".into());
        }
        if self.quit_at == Some(n) {
            fw.quit(9);
        }
        true
    }
    fn on_idle(&mut self, n: u32) -> bool {
        self.log.borrow_mut().push(format!("idle {} {n}", self.name));
        true
    }
}

#[test]
fn a_new_framework_has_the_command_line_x() {
    // The constructor builds its CmdLine from "X"; sInit replaces it.
    let (fw, _) = setup(true, true);
    assert_eq!(fw.command_line(), ["X"]);
    fw.s_init(&["sc4".into(), "-w".into()], false);
    assert_eq!(fw.command_line(), ["sc4", "-w"]);
}

#[test]
fn a_service_adds_itself_to_tick_and_idle_from_its_own_init() {
    let log: Log = Rc::default();
    let fw = Framework::new();
    let s = Caller::new(&fw, &log, "s", 50);
    s.borrow_mut().add_self_in_init = true;
    assert!(fw.add_system_service(s.clone()));
    fw.pre_app_init();
    for _ in 0..4 {
        fw.on_idle();
    }
    assert_eq!(*log.borrow(), ["init s", "tick s 0", "tick s 1", "tick s 2", "tick s 3", "idle s 1"]);
    assert!(s.borrow().is_service_running());
}

#[test]
fn add_to_tick_while_another_service_is_ticking() {
    let log: Log = Rc::default();
    let fw = Framework::new();
    let a = Caller::new(&fw, &log, "a", 1);
    let b = Caller::new(&fw, &log, "b", 2);
    a.borrow_mut().friend = Some(b.clone());
    assert!(fw.add_to_tick(a.clone()));
    fw.on_idle();
    fw.on_idle();
    // The dispatch walks a copy of the list: b gets the next tick, not the current one.
    assert_eq!(*log.borrow(), ["tick a 0", "tick a 1", "tick b 1"]);
}

#[test]
fn nested_on_idle_ticks_the_other_services_and_counts() {
    // The original calls every tick service again from the nested OnIdle, the
    // one that is ticking included. A service held in a RefCell cannot be entered twice: the nested
    // dispatch leaves it out and reaches the others.
    let log: Log = Rc::default();
    let fw = Framework::new();
    let first = Caller::new(&fw, &log, "first", 1);
    let nest = Caller::new(&fw, &log, "nest", 2);
    let last = Caller::new(&fw, &log, "last", 3);
    nest.borrow_mut().nested_idle_at = Some(1);
    for s in [&first, &nest, &last] {
        assert!(fw.add_to_tick(s.clone()));
    }
    assert!(fw.add_to_on_idle(last.clone()));
    for _ in 0..3 {
        fw.on_idle();
    }
    assert_eq!(
        *log.borrow(),
        [
            "tick first 0",
            "tick nest 0",
            "tick last 0",
            "tick first 1",
            "tick nest 1",
            "nested begin",
            "tick first 2",
            "tick last 2",
            "nested end",
            "tick last 1",
            // The nested OnIdle took tick 2, so this is tick 3 and the fourth tick: idle.
            "tick first 3",
            "tick nest 3",
            "tick last 3",
            "idle last 1",
        ]
    );
}

#[test]
fn run_without_an_event_pump_idles_until_quit() {
    let (fw, log) = setup(true, true);
    let app = Rc::new(RefCell::new(RunLater { base: AppBase::new("SC4") }));
    fw.set_application(app);
    assert!(fw.s_init(&[], false));
    let ticker = Caller::new(&fw, &log, "t", 70);
    ticker.borrow_mut().quit_at = Some(2);
    assert!(fw.add_to_tick(ticker.clone()));
    log.borrow_mut().clear();
    assert!(fw.s_run());
    // Quit at tick 2 ends the loop; ticking is enabled, so Run idles once more.
    assert_eq!(*log.borrow(), ["tick t 0", "tick t 1", "tick t 2", "tick t 3"]);
    assert_eq!(fw.exit_code(), 9);
}

/// `Run`: the cursor prologue runs once, before the first pump.
#[test]
fn run_calls_the_show_cursor_prologue_once_before_the_loop() {
    let (fw, log) = setup(true, true);
    let app = Rc::new(RefCell::new(RunLater { base: AppBase::new("SC4") }));
    fw.set_application(app);
    assert!(fw.s_init(&[], false));
    let l2 = log.clone();
    fw.set_run_show_cursor(Some(Rc::new(move || l2.borrow_mut().push("show cursor".into()))));
    let ticker = Caller::new(&fw, &log, "t", 70);
    ticker.borrow_mut().quit_at = Some(1);
    assert!(fw.add_to_tick(ticker.clone()));
    log.borrow_mut().clear();
    let l3 = log.clone();
    fw.run_with(move |_| {
        l3.borrow_mut().push("pump".into());
        true
    });
    assert_eq!(*log.borrow(), ["show cursor", "pump", "tick t 0", "pump", "tick t 1", "tick t 2"]);
    // Without the hook, Run goes straight to the loop.
    fw.set_run_show_cursor(None);
    log.borrow_mut().clear();
    fw.run_with(|_| true);
    assert!(!log.borrow().iter().any(|l| l == "show cursor"));
}

/// FrameworkApp's default `Run`: false, the framework runs the loop.
struct RunLater {
    base: AppBase,
}

impl SystemServiceInterface for RunLater {
    fn service_id(&self) -> u32 {
        self.base.service.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.service.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.service.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.service.set_service_running(r);
    }
}

impl AppMut for RunLater {
    fn module_name(&self) -> &str {
        &self.base.module_name
    }
}

/// A service that logs its destruction.
struct Leaver {
    base: SystemService,
    log: Log,
}

impl Drop for Leaver {
    fn drop(&mut self) {
        self.log.borrow_mut().push("dropped".into());
    }
}

impl SystemServiceInterface for Leaver {
    fn service_id(&self) -> u32 {
        self.base.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.set_service_running(r);
    }
}

#[test]
fn remove_system_service_releases_every_reference_the_framework_holds() {
    // Priority map, ID map, tick list and idle list each hold one (AutoRefCount).
    let log: Log = Rc::default();
    let fw = Framework::new();
    let s: ServiceRef = Rc::new(RefCell::new(Leaver { base: SystemService::new(5, 0), log: log.clone() }));
    assert!(fw.add_system_service(s.clone()));
    assert!(fw.add_to_tick(s.clone()));
    assert!(fw.add_to_on_idle(s.clone()));
    assert_eq!(Rc::strong_count(&s), 5);
    assert!(fw.remove_system_service(&s));
    assert_eq!(Rc::strong_count(&s), 1);
    assert!(fw.get_system_service(5).is_none());
    assert!(log.borrow().is_empty());
    drop(s);
    assert_eq!(*log.borrow(), ["dropped"]);
}

/// The default streams know their direction: the output streams answer the generic object ID and
/// the output-stream ID, the input stream the generic ID and the input-stream ID; the other
/// direction and unknown IDs are refused. A slot only takes a stream of its own direction.
/// The registry handle answers the framework's three interface IDs only.
#[test]
fn null_stream_directions_and_handle_faces() {
    use av_base::framework::{IID_IGZISTREAM, IID_IGZOSTREAM, StreamDirection};
    use framework::Object;
    let (fw, _) = setup(true, true);
    let out = fw.std_out();
    assert_eq!(out.direction(), StreamDirection::Output);
    assert!(out.answers(IID_IGZOSTREAM));
    assert!(out.answers(IID_OBJECT));
    assert!(!out.answers(IID_IGZISTREAM));
    assert!(!out.answers(5));
    let inp = fw.std_in();
    assert_eq!(inp.direction(), StreamDirection::Input);
    assert!(inp.answers(IID_IGZISTREAM));
    assert!(!inp.answers(IID_IGZOSTREAM));
    assert!(fw.get_stream(0, IID_IGZOSTREAM).is_some());
    assert!(fw.get_stream(0, IID_IGZISTREAM).is_none());
    assert!(fw.get_stream(2, IID_IGZISTREAM).is_some());
    assert!(fw.get_stream(3, IID_OBJECT).is_none());
    // a slot refuses a stream of the wrong direction and is left empty
    assert!(!fw.set_stream(0, Some(inp.clone())));
    assert!(!Rc::ptr_eq(&fw.std_out(), &out));
    assert!(fw.set_stream(1, Some(out.clone())));
    assert!(Rc::ptr_eq(&fw.std_err(), &out));
    assert!(!fw.set_stream(2, Some(out)));
    assert!(fw.set_stream(2, Some(inp.clone())));
    assert!(Rc::ptr_eq(&fw.std_in(), &inp));
    let h = Rc::new(fw.query_interface(1).unwrap());
    assert!(h.clone().by_id(IID_OBJECT).is_some());
    assert!(h.clone().by_id(602_566_817).is_some());
    assert!(h.clone().by_id(IID_IGZISTREAM).is_none());
}

/// A tick service that loads a "city" on the frame its tick number reaches `at` and pins the phase there, as the test takeover does on each tick.
struct Loader {
    base: SystemService,
    fw: Weak<Framework>,
    at: u32,
    log: Log,
}

impl SystemServiceInterface for Loader {
    fn service_id(&self) -> u32 {
        self.base.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.base.set_service_id(id);
    }
    fn service_priority(&self) -> i32 {
        self.base.service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.base.service_tick_priority()
    }
    fn is_service_running(&self) -> bool {
        self.base.is_service_running()
    }
    fn set_service_running(&mut self, r: bool) {
        self.base.set_service_running(r);
    }
    fn on_tick(&mut self, n: u32) -> bool {
        self.log.borrow_mut().push(format!("tick {n}"));
        if n == self.at {
            self.log.borrow_mut().push("takeover".into());
            self.fw.upgrade().unwrap().e2e_align_tick_phase();
        }
        true
    }
}

/// `OnIdle` runs the idle services only when the tick counter is a multiple of `onIdleInterval` (4). The counter counts the boot's frames, so without a pin the first idle pass after a load comes 0-3 frames later depending on the boot's length. For example, a 24-hour clock with an idle service drifts against the sim steps.
/// After `e2e_align_tick_phase`, whatever frame the load lands on, the idle pass runs in the load's own frame and then every 4 frames, and the tick numbers handed to `OnTick` only grow.
#[test]
fn aligned_tick_phase_makes_the_first_idle_after_a_load_independent_of_the_boot_length() {
    let mut patterns = Vec::new();
    for boot in 0..8u32 {
        let log: Log = Rc::default();
        let fw = Framework::new();
        let loader: ServiceRef = Rc::new(RefCell::new(Loader {
            base: SystemService::new(1, 0),
            fw: Rc::downgrade(&fw),
            at: boot + 10,
            log: log.clone(),
        }));
        assert!(fw.add_to_tick(loader));
        assert!(fw.add_to_on_idle(Svc::new(&log, "clock", 2, 0)));
        for _ in 0..boot + 10 + 9 {
            fw.on_idle();
        }
        let l = log.borrow();
        let ticks: Vec<u32> = l.iter().filter_map(|s| s.strip_prefix("tick ").and_then(|n| n.parse().ok())).collect();
        assert!(ticks.windows(2).all(|w| w[0] < w[1]), "boot {boot}: tick numbers only grow: {ticks:?}");
        let k = l.iter().position(|s| s == "takeover").expect("the load ran");
        // The frames after the takeover (0 = the load's own) that have an idle pass.
        let mut frame = 0;
        let mut idles = Vec::new();
        for s in &l[k + 1..] {
            if s.starts_with("tick ") {
                frame += 1;
            } else if s.starts_with("idle clock") {
                idles.push(frame);
            }
        }
        assert_eq!(fw.tick_count() % 4, 0, "boot {boot}: 8 frames after an aligned load");
        patterns.push(idles);
    }
    assert!(patterns.iter().all(|p| p == &[0, 4, 8]), "the same idle frames for every boot length: {patterns:?}");
}

/// Every load, the first and every later one alike, moves the counter forward to the next multiple of
/// the interval (already on one, it stays).
#[test]
fn aligned_tick_phase_moves_the_counter_forward_to_the_next_multiple() {
    let fw = Framework::new();
    for _ in 0..8 {
        fw.on_idle();
    }
    assert_eq!(fw.tick_count(), 8);
    fw.e2e_align_tick_phase();
    assert_eq!(fw.tick_count(), 8);
    fw.on_idle();
    fw.e2e_align_tick_phase();
    assert_eq!(fw.tick_count(), 12, "a reload moves 9 to the next multiple of 4");
    fw.set_on_idle_interval(3);
    fw.on_idle();
    fw.e2e_align_tick_phase();
    assert_eq!(fw.tick_count(), 15, "a reload moves 13 to 15 with an interval of 3");
}

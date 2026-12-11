use super::*;
use crate::command::{CommandParameterSet, Message2CommandDispatcherMessage, STATUS_PARAMETER_ID};
use crate::property::VariantCom;
use av_iface::msg::{self, MessageId};
use framework::object::RoleLookup as _;

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}
fn push(log: &Log, s: String) {
    log.borrow_mut().push(s);
}

struct TWin {
    id: u32,
    w: i32,
    h: i32,
    kind: &'static str,
    children: RefCell<Vec<Rc<TWin>>>,
    log: Log,
}
fn win(id: u32, w: i32, h: i32, kind: &'static str, log: &Log) -> Rc<TWin> {
    Rc::new(TWin { id, w, h, kind, children: RefCell::new(Vec::new()), log: log.clone() })
}
fn id_of(w: &Rc<dyn CommandWin>) -> u32 {
    w.get_id()
}
impl Drop for TWin {
    fn drop(&mut self) {
        push(&self.log, format!("drop win {}", self.id));
    }
}
struct TList(Log, u32);
impl CommandListBox for TList {
    fn set_selection(&self, index: i32, b: bool) -> bool {
        push(&self.0, format!("list {} set {index} {}", self.1, u8::from(b)));
        true
    }
}
struct TGrid(Log, u32);
impl CommandGrid for TGrid {
    fn set_selection(&self, a: i32, b: i32) -> bool {
        push(&self.0, format!("grid {} set {a} {b}", self.1));
        true
    }
}
impl CommandWin for TWin {
    fn get_id(&self) -> u32 {
        self.id
    }
    fn get_child_window_from_id_recursive(&self, id: u32) -> Option<Rc<dyn CommandWin>> {
        for c in self.children.borrow().iter() {
            if c.id == id {
                return Some(c.clone() as Rc<dyn CommandWin>);
            }
            if let Some(w) = c.get_child_window_from_id_recursive(id) {
                return Some(w);
            }
        }
        None
    }
    fn query_interface(&self, iid: u32) -> Option<CommandWinFace> {
        push(&self.log, format!("qi {} {iid:#x}", self.id));
        match (iid, self.kind) {
            (IID_IGZ_WIN_BTN, "btn") => Some(CommandWinFace::Button),
            (IID_IGZ_WIN_LIST_BOX, "list") => Some(CommandWinFace::ListBox(Rc::new(TList(self.log.clone(), self.id)))),
            (IID_GZ_WIN_GRID, "grid") => Some(CommandWinFace::Grid(Rc::new(TGrid(self.log.clone(), self.id)))),
            _ => None,
        }
    }
    fn get_w(&self) -> i32 {
        self.w
    }
    fn get_h(&self) -> i32 {
        self.h
    }
    fn win_move_to(&self, x: i32, y: i32) -> bool {
        push(&self.log, format!("move {} {x} {y}", self.id));
        true
    }
    fn window_to_screen_coordinates(&self, x: &mut i32, y: &mut i32) {
        *x += 100;
        *y += 200;
    }
    fn show_window(&self) -> bool {
        push(&self.log, format!("show {}", self.id));
        true
    }
    fn hide_window(&self) -> bool {
        push(&self.log, format!("hide {}", self.id));
        true
    }
    fn set_caption(&self, s: &EngineString) -> bool {
        push(&self.log, format!("caption {} {}", self.id, s.as_str()));
        true
    }
}

struct TWinMgr {
    main: RefCell<Option<Rc<TWin>>>,
    log: Log,
}
impl Drop for TWinMgr {
    fn drop(&mut self) {
        push(&self.log, "drop wm".into());
    }
}
impl CommandWinMgr for TWinMgr {
    fn get_main_window(&self) -> Option<Rc<dyn CommandWin>> {
        push(&self.log, "wm main".into());
        self.main.borrow().clone().map(|w| w as Rc<dyn CommandWin>)
    }
    fn post_message_to_target(&self, win: &Rc<dyn CommandWin>, m: &Message) -> bool {
        push(&self.log, format!("post {} {} {} {} {}", id_of(win), m.msg_type, m.data1, m.data2, m.data3));
        true
    }
    fn destroy_window(&self, win: &Rc<dyn CommandWin>) -> bool {
        push(&self.log, format!("destroy {}", id_of(win)));
        true
    }
    /// The caller keeps only the low 32 bits of the result, so the high half is discarded.
    fn do_modal_win(&self, win: &Rc<dyn CommandWin>) -> i64 {
        push(&self.log, format!("modal {}", id_of(win)));
        0x1_0000_0007
    }
    fn msg_box(&self, text: &EngineString, title: &EngineString, flags: u32, b: bool, x: u32) -> u32 {
        push(&self.log, format!("msgbox {} {} {flags} {} {x}", text.as_str(), title.as_str(), u8::from(b)));
        0
    }
}

struct TCanvas {
    pos: Cell<(i32, i32)>,
    log: Log,
}
impl Drop for TCanvas {
    fn drop(&mut self) {
        push(&self.log, "drop canvas".into());
    }
}
impl CommandCanvas for TCanvas {
    fn last_cursor_position_x(&self) -> i32 {
        self.pos.get().0
    }
    fn last_cursor_position_y(&self) -> i32 {
        self.pos.get().1
    }
}

/// The target: logs the input messages; a cursor move (event 13) moves the canvas
/// cursor, as the canvas does when the system cursor moves.
struct TTarget {
    canvas: Option<Rc<TCanvas>>,
    log: Log,
}
impl Drop for TTarget {
    fn drop(&mut self) {
        push(&self.log, "drop target".into());
    }
}
impl framework::message2::MessageTarget2Interface for TTarget {
    fn do_message(&self, m: &MessageRef) -> bool {
        let key = m
            .query_message_face(graphic::simgl::canvas_message::IID_IGZKEYMESSAGE)
            .and_then(|f| f.role::<dyn KeyMessageInterface>());
        let mouse = m
            .query_message_face(graphic::simgl::canvas_message::IID_IGZMOUSEMESSAGE)
            .and_then(|f| f.role::<dyn MouseMessageInterface>());
        if let Some(k) = key {
            push(&self.log, format!("key {} {} {}", k.event_type(), k.key().cast_signed(), k.key_flags()));
        } else if let Some(k) = mouse {
            assert_eq!(k.get_type(), MOUSE_MESSAGE_TYPE);
            let (x, y) = k.position();
            push(&self.log, format!("mouse {} {} {} {} {}", k.event_type(), x, y, k.key_flags(), k.wheel_delta()));
            if k.event_type() == 13
                && let Some(c) = &self.canvas
            {
                c.pos.set((x, y));
            }
        }
        true
    }
}

/// Timer double: `GetElapsedTime` returns `elapsed`; Delay is counted (guarded).
struct TTimer {
    elapsed: Rc<Cell<u32>>,
    running: bool,
    delays: u32,
    log: Log,
}
impl Drop for TTimer {
    fn drop(&mut self) {
        push(&self.log, "drop timer".into());
    }
}
impl CommandTimer for TTimer {
    fn is_timer_running(&self) -> bool {
        self.running
    }
    fn start(&mut self) {
        self.running = true;
        push(&self.log, "timer start".into());
    }
    fn get_elapsed_time(&self) -> u32 {
        self.elapsed.get()
    }
    fn restart(&mut self) {
        push(&self.log, "timer restart".into());
    }
    fn delay(&mut self, ms: u32) {
        self.delays += 1;
        assert!(self.delays < 1000, "MoveCursorToPosition did not finish");
        push(&self.log, format!("timer delay {ms}"));
    }
    fn stop(&mut self) {
        self.running = false;
        push(&self.log, "timer stop".into());
    }
}

struct TCs(Log);
impl CommandServerReg for TCs {
    fn register_command(&self, id: u32, name: &str, d: Option<&str>) -> bool {
        assert!(d.is_none());
        push(&self.0, format!("reg {id:#x} {name}"));
        true
    }
    fn unregister_command(&self, id: u32) -> bool {
        push(&self.0, format!("unreg {id:#x}"));
        true
    }
    fn convert_command_to_string(&self, _: u32, _: &dyn CommandParameterSetInterface, _: &mut EngineString) -> bool {
        unreachable!()
    }
    fn create_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface> {
        unreachable!()
    }
    fn enumerate_commands(&self, _: &mut Vec<u32>) {
        unreachable!()
    }
    fn execute_command(&self, _: &str, _: u32, _: Option<&std::rc::Rc<dyn CommandParameterSetInterface>>) -> i32 {
        unreachable!()
    }
    fn execute_command_formatted(
        &self,
        _: &str,
        _: Option<&std::rc::Rc<dyn CommandParameterSetInterface>>,
        _: &[i32],
    ) -> i32 {
        unreachable!()
    }
    fn execute_command_params(
        &self,
        _: u32,
        _: Option<Rc<dyn CommandParameterSetInterface>>,
        _: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        unreachable!()
    }
    fn get_command_dispatcher(&self) -> Option<Rc<dyn av_iface::sl::CommandDispatcher>> {
        unreachable!()
    }
    fn get_command_id(&self, _: &EngineString) -> u32 {
        unreachable!()
    }
    fn get_command_info(&self, _: u32, _: &mut EngineString, _: Option<&mut EngineString>) -> bool {
        unreachable!()
    }
    fn register_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
    fn register_command_parameter_info(&self, _: u32, _: Option<&str>) -> bool {
        unreachable!()
    }
    fn register_commands(&self, _: &[(u32, &str, Option<&str>)], _: u32) -> bool {
        unreachable!()
    }
    fn set_command_dispatcher(&self, _: Option<Rc<dyn av_iface::sl::CommandDispatcher>>) -> bool {
        unreachable!()
    }
    fn unregister_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
    fn unregister_commands(&self, _: &[(u32, &str)]) {
        unreachable!()
    }
}

struct TMs2(Log);
impl MessageServer2Interface for TMs2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _: &TargetRef, t: u32) -> bool {
        push(&self.0, format!("add {t:#x}"));
        true
    }
    fn remove_notification(&self, _: &TargetRef, t: u32) -> bool {
        push(&self.0, format!("remove {t:#x}"));
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        unreachable!()
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {
        unreachable!()
    }
}

struct TGs(Log);
impl CommandGraphicSystem for TGs {
    fn enable_cursor_emulation(&self, enable: bool) {
        push(&self.0, format!("emulate {}", u8::from(enable)));
    }
}

/// `GetFramework()` double. `appear` is the window `WaitForWindow` waits for: it is added
/// under the main window on the second `GameDelay`.
struct TFw {
    wm: Option<Rc<TWinMgr>>,
    canvas: Option<Rc<TCanvas>>,
    cs: bool,
    gs: bool,
    created: RefCell<Option<Rc<TWin>>>,
    appear: RefCell<Option<Rc<TWin>>>,
    delays: Cell<u32>,
    log: Log,
}
impl CommandSupportFramework for TFw {
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>> {
        push(&self.log, "get wm".into());
        self.wm.clone().map(|w| w as Rc<dyn CommandWinMgr>)
    }
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>> {
        push(&self.log, "get canvas".into());
        self.canvas.clone().map(|c| c as Rc<dyn CommandCanvas>)
    }
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>> {
        push(&self.log, "get cs".into());
        self.cs.then(|| Rc::new(TCs(self.log.clone())) as Rc<dyn CommandServerReg>)
    }
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>> {
        self.gs.then(|| Rc::new(TGs(self.log.clone())) as Rc<dyn CommandGraphicSystem>)
    }
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        push(&self.log, "get ms2".into());
        Some(Rc::new(TMs2(self.log.clone())))
    }
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: &Rc<dyn CommandWin>,
        id: u32,
    ) -> Option<Rc<dyn CommandWin>> {
        push(
            &self.log,
            format!("create {:#x} {:#x} {:#x} {} {id}", key.type_id, key.group_id, key.instance_id, id_of(parent)),
        );
        self.created.borrow().clone().map(|w| w as Rc<dyn CommandWin>)
    }
    fn game_delay(&self, ms: u32, wait_for_close: bool) {
        push(&self.log, format!("gamedelay {ms} {}", u8::from(wait_for_close)));
        self.delays.set(self.delays.get() + 1);
        assert!(self.delays.get() < 10, "WaitForWindow did not finish");
        if self.delays.get() == 2 {
            let w = self.appear.borrow_mut().take().expect("window to show");
            let main = self.wm.as_ref().unwrap().main.borrow().clone().unwrap();
            main.children.borrow_mut().push(w);
        }
    }
    fn set_debug_level(&self, _: i32) {
        unreachable!("not called by cGZWinCommandSystemSupport")
    }
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>> {
        unreachable!("not called by cGZWinCommandSystemSupport")
    }
    fn with_utility_services(&self, _: &mut dyn FnMut(&crate::utility::UtilityServices<'_>)) {
        unreachable!("not called by cGZWinCommandSystemSupport")
    }
}

struct Env {
    sup: Rc<WinCommandSystemSupport>,
    fw: Rc<TFw>,
    main: Rc<TWin>,
    canvas: Rc<TCanvas>,
    elapsed: Rc<Cell<u32>>,
    log: Log,
}

/// A support with every service, the main window (id 1) holding 5 (plain, 40x20) which
/// holds 9 (button, 40x20), plus 11 (list box), 12 (grid); Init done and the log cleared.
fn env() -> Env {
    let log: Log = Rc::default();
    let main = win(1, 800, 600, "", &log);
    let w5 = win(5, 40, 20, "", &log);
    w5.children.borrow_mut().push(win(9, 40, 20, "btn", &log));
    main.children.borrow_mut().push(w5);
    main.children.borrow_mut().push(win(11, 10, 10, "list", &log));
    main.children.borrow_mut().push(win(12, 10, 10, "grid", &log));
    let wm = Rc::new(TWinMgr { main: RefCell::new(Some(main.clone())), log: log.clone() });
    let canvas = Rc::new(TCanvas { pos: Cell::new((0, 0)), log: log.clone() });
    let fw = Rc::new(TFw {
        wm: Some(wm),
        canvas: Some(canvas.clone()),
        cs: true,
        gs: true,
        created: RefCell::new(None),
        appear: RefCell::new(None),
        delays: Cell::new(0),
        log: log.clone(),
    });
    let elapsed = Rc::new(Cell::new(1000));
    let timer = TTimer { elapsed: elapsed.clone(), running: false, delays: 0, log: log.clone() };
    let sup = WinCommandSystemSupport::new(Some(fw.clone()), Box::new(timer));
    assert!(sup.init());
    *sup.input_target.borrow_mut() = Some(Rc::new(TTarget { canvas: Some(canvas.clone()), log: log.clone() }));
    take(&log);
    Env { sup, fw, main, canvas, elapsed, log }
}

enum V {
    U(u32),
    I(i32),
    F(f32),
    B(bool),
    S(&'static str),
}
fn var(v: &V) -> VariantCom {
    match *v {
        V::U(x) => VariantCom::from_uint32(x),
        V::I(x) => VariantCom::from_sint32(x),
        V::F(x) => VariantCom::from_float32(x),
        V::B(x) => VariantCom::from_bool(x),
        V::S(s) => {
            let c = VariantCom::new();
            c.set_val_string(&EngineString::from_str(s));
            c
        }
    }
}
fn pset(vals: &[V]) -> Rc<CommandParameterSet> {
    let p = CommandParameterSet::new();
    for v in vals {
        p.append_parameter(&var(v));
    }
    p
}
/// Sends command `ty` as the dispatcher does (GetVoid1/GetVoid2) and returns the output set.
fn send(sup: &WinCommandSystemSupport, ty: u32, vals: &[V]) -> Rc<CommandParameterSet> {
    let po = CommandParameterSet::new();
    let msg: MessageRef = Message2CommandDispatcherMessage::with_sets(ty, pset(vals), po.clone());
    assert!(framework::message2::MessageTarget2Interface::do_message(sup, &msg), "DoMessage always returns true");
    po
}
fn status(po: &CommandParameterSet) -> Option<i32> {
    po.get_parameter(STATUS_PARAMETER_ID).map(|v| v.get_val_sint32_2())
}

const CLICK: u32 = 0xcba12cfa;
const SHOW: u32 = 0xabb151c8;
const TEXT: u32 = 0xeba12cfd;
const GEN: u32 = 0x8ba12cf2;
const CREATE: u32 = 0xabb17c0e;
const PRESENT: u32 = 0xaba12ce8;
const MOVE_CURSOR: u32 = 0x0ba11ef8;
const DESTROY: u32 = 0xebb151d7;
const SELECT: u32 = 0x2ba12da6;
const ENABLE: u32 = 0x4ba12cee;
const MOVE_WIN: u32 = 0x4bb151b8;
const CURSOR_TO_WIN: u32 = 0x4ba12ce5;
const WAIT: u32 = 0x4ba6c540;

fn sorted_types() -> Vec<u32> {
    let mut t: Vec<u32> = WIN_COMMANDS.iter().map(|c| c.0).collect();
    t.sort_unstable();
    t
}

/// Constructor: zeroes the refcount, the init flag and the server and handle fields, and sets the input counter to 0.
/// Stores the timer, then registers the 14 message types with `AddMessageType`. The set keeps them in ascending order, which is the order `AddAllNotifications` walks.
#[test]
fn ctor_zeroes_members_and_adds_the_14_types() {
    let log: Log = Rc::default();
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let sup = WinCommandSystemSupport::new(None, Box::new(timer));
    assert_eq!(sup.auto_msg.borrow().types().collect::<Vec<_>>(), sorted_types());
    assert_eq!(sup.ref_count.get(), 0);
    assert!(!sup.is_initialized());
    assert!(sup.win_mgr.borrow().is_none() && sup.main_window.borrow().is_none());
    assert!(sup.canvas.borrow().is_none() && sup.input_target.borrow().is_none());
    assert!(sup.timer.borrow().is_some());
    assert_eq!(sup.user_input_count(), 0);
    // Checks that querying the derived object for the command-system-support interface succeeds.
    assert!(sup.query_interface(IID_GZ_COMMAND_SYSTEM_SUPPORT).is_some());
    assert_eq!(sup.ref_count.get(), 1);
    assert_eq!(take(&log), [] as [std::string::String; 0]);
}

/// Drop: releases the timer first, then releases the four held references in order. No notification is removed.
#[test]
fn dtor_releases_timer_then_members_in_order() {
    let log: Log = Rc::default();
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let sup = WinCommandSystemSupport::new(None, Box::new(timer));
    *sup.win_mgr.borrow_mut() = Some(Rc::new(TWinMgr { main: RefCell::new(None), log: log.clone() }));
    *sup.main_window.borrow_mut() = Some(win(3, 0, 0, "", &log));
    *sup.canvas.borrow_mut() = Some(Rc::new(TCanvas { pos: Cell::new((0, 0)), log: log.clone() }));
    *sup.input_target.borrow_mut() = Some(Rc::new(TTarget { canvas: None, log: log.clone() }));
    drop(sup);
    assert_eq!(take(&log), ["drop timer", "drop target", "drop canvas", "drop win 3", "drop wm"]);
}

/// Init: gets the window manager and its main window, then the canvas, then calls `AddAllNotifications`. That looks up the message server and registers the types in ascending order.
/// Then gets the command server and calls `RegisterCommand` 14 times, in source order. A second Init returns true immediately.
#[test]
fn init_looks_up_services_and_registers_in_order() {
    let log: Log = Rc::default();
    let main = win(1, 0, 0, "", &log);
    let wm = Rc::new(TWinMgr { main: RefCell::new(Some(main.clone())), log: log.clone() });
    let mk = |cs: bool| {
        Rc::new(TFw {
            wm: Some(wm.clone()),
            canvas: Some(Rc::new(TCanvas { pos: Cell::new((0, 0)), log: log.clone() })),
            cs,
            gs: false,
            created: RefCell::new(None),
            appear: RefCell::new(None),
            delays: Cell::new(0),
            log: log.clone(),
        })
    };
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let sup = WinCommandSystemSupport::new(Some(mk(true)), Box::new(timer));
    assert!(sup.init());
    let mut want: Vec<String> = vec!["get wm".into(), "wm main".into(), "get canvas".into(), "get ms2".into()];
    want.extend(sorted_types().iter().map(|t| format!("add {t:#x}")));
    want.push("get cs".into());
    want.extend(WIN_COMMANDS.iter().map(|(id, n)| format!("reg {id:#x} {n}")));
    assert_eq!(take(&log), want);
    assert!(sup.is_initialized());
    assert_eq!(sup.main_window.borrow().as_ref().map(id_of), Some(1));
    assert!(sup.win_mgr.borrow().is_some() && sup.canvas.borrow().is_some());
    assert!(sup.init());
    assert_eq!(take(&log), [] as [std::string::String; 0]);

    // No command server: the registrations are skipped (`if (l40 != 0)`), Init still true.
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let sup = WinCommandSystemSupport::new(Some(mk(false)), Box::new(timer));
    assert!(sup.init());
    let got = take(&log);
    assert_eq!(got.last().map(String::as_str), Some("get cs"));
    assert!(!got.iter().any(|l| l.starts_with("reg")));
}

/// Init calls `GetMainWindow` on the window manager without a null test: no window manager
/// crashes the original.
#[test]
#[should_panic(expected = "cIGZWinMgr")]
fn init_without_win_mgr_panics_like_the_original() {
    let log: Log = Rc::default();
    let fw = Rc::new(TFw {
        wm: None,
        canvas: None,
        cs: false,
        gs: false,
        created: RefCell::new(None),
        appear: RefCell::new(None),
        delays: Cell::new(0),
        log: log.clone(),
    });
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log };
    WinCommandSystemSupport::new(Some(fw), Box::new(timer)).init();
}

/// Shutdown does nothing before Init. Otherwise it releases the held references, calls `RemoveAllNotifications` (ascending), then calls `UnregisterCommand` 14 times in source order.
/// Init works again afterwards.
#[test]
fn shutdown_releases_and_unregisters() {
    let e = env();
    assert!(e.sup.shutdown());
    let mut want: Vec<String> = vec!["get ms2".into()];
    want.extend(sorted_types().iter().map(|t| format!("remove {t:#x}")));
    want.push("get cs".into());
    want.extend(WIN_COMMANDS.iter().map(|(id, _)| format!("unreg {id:#x}")));
    assert_eq!(take(&e.log), want);
    assert!(!e.sup.is_initialized());
    assert!(e.sup.main_window.borrow().is_none());
    assert!(e.sup.win_mgr.borrow().is_none());
    assert!(e.sup.canvas.borrow().is_none());
    assert!(e.sup.shutdown());
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
    assert!(e.sup.init());
    assert_eq!(take(&e.log).iter().filter(|l| l.starts_with("reg")).count(), 14);

    let log: Log = Rc::default();
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let fresh = WinCommandSystemSupport::new(None, Box::new(timer));
    assert!(fresh.shutdown(), "not initialized: returns true without touching the framework");
}

/// `GetWindow`: parameter 0 is the ID and parameter 1 is the parent ID (0 means the main window). Both lookups are recursive. If there is no main window or no parent, it returns null.
#[test]
fn get_window_searches_from_main_or_parent() {
    let e = env();
    let find = |id: u32, parent: u32| e.sup.get_window(&*pset(&[V::U(id), V::U(parent)])).map(|w| id_of(&w));
    assert_eq!(find(9, 0), Some(9));
    assert_eq!(find(9, 5), Some(9));
    assert_eq!(find(5, 0), Some(5));
    assert_eq!(find(9, 11), None);
    assert_eq!(find(9, 77), None);
    assert_eq!(find(77, 0), None);
    *e.sup.main_window.borrow_mut() = None;
    assert_eq!(find(9, 0), None);
}

/// `EnableUserInput`: if neither keyboard nor cursor input is affected, it does nothing. The counter goes up on enable and down on disable, never below 0.
/// Cursor emulation switches only on the 0 to 1 and 1 to 0 transitions, and only when the graphics system interface exists.
#[test]
fn enable_user_input_counts_and_switches_emulation() {
    let e = env();
    let s = &e.sup;
    s.enable_user_input(true, false, false);
    assert_eq!((s.user_input_count(), take(&e.log).len()), (0, 0));
    s.enable_user_input(true, true, false);
    assert_eq!((s.user_input_count(), take(&e.log)), (1, vec!["emulate 1".to_string()]));
    s.enable_user_input(true, false, true);
    assert_eq!((s.user_input_count(), take(&e.log).len()), (2, 0));
    s.enable_user_input(false, true, true);
    assert_eq!((s.user_input_count(), take(&e.log).len()), (1, 0));
    s.enable_user_input(false, false, true);
    assert_eq!((s.user_input_count(), take(&e.log)), (0, vec!["emulate 0".to_string()]));
    s.enable_user_input(false, true, true);
    assert_eq!((s.user_input_count(), take(&e.log).len()), (0, 0));

    let log: Log = Rc::default();
    let timer = TTimer { elapsed: Rc::default(), running: false, delays: 0, log: log.clone() };
    let bare = WinCommandSystemSupport::new(None, Box::new(timer));
    bare.enable_user_input(true, true, true);
    assert_eq!(bare.user_input_count(), 1, "no framework: the counter still moves");
}

/// `LowLevelSetCursorScreenPosition`: only acts when the input counter is non-zero. It then sends a mouse message (event 13, the point, flags 0, wheel 0) to the target's message handler.
#[test]
fn low_level_cursor_needs_the_counter() {
    let e = env();
    e.sup.low_level_set_cursor_screen_position(3, 4);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
    e.sup.st.borrow_mut().user_input_count = 1;
    e.sup.low_level_set_cursor_screen_position(3, 4);
    assert_eq!(take(&e.log), ["mouse 13 3 4 0 0"]);
    assert_eq!(e.canvas.pos.get(), (3, 4));
}

/// `MoveCursorToPosition` with wait false: performs one step, returns status 1, and leaves the timer running.
/// step = elapsed * max(4, speed) / 1000. The new point is truncated (`cvttss2si`) from dx * step / dist + cursor.
#[test]
fn move_cursor_without_wait_takes_one_step() {
    let e = env();
    e.sup.st.borrow_mut().user_input_count = 1;
    let po = CommandParameterSet::new();
    e.sup.move_cursor_to_position(100, 0, 10.0, false, &*po);
    assert_eq!(take(&e.log), ["timer start", "timer restart", "mouse 13 10 0 0 0"]);
    assert_eq!(status(&po), Some(1));
    // Running timer: no second Start. speed 1 is raised to 4 (`maxss`): step 4.
    e.sup.move_cursor_to_position(100, 0, 1.0, false, &*po);
    assert_eq!(take(&e.log), ["timer restart", "mouse 13 14 0 0 0"]);
    // step < 2 (100 ms * 4 / 1000 = 0.4): no Restart, no move.
    e.elapsed.set(100);
    e.sup.move_cursor_to_position(100, 0, 4.0, false, &*po);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
    assert_eq!(status(&po), Some(1));
    // Diagonal: (120, 210) from (14, 0), step 10: truncation of 14 + 106*10/d, 0 + 210*10/d.
    e.elapsed.set(1000);
    e.sup.move_cursor_to_position(120, 210, 10.0, false, &*po);
    assert_eq!(take(&e.log), ["timer restart", "mouse 13 18 8 0 0"]);
}

/// `MoveCursorToPosition` with wait: the target is overwritten with each new point, so the next distance is measured from the cursor to that point. After one step that distance is 0, the loop ends, and the final `LowLevelSetCursorScreenPosition` repeats the first point.
/// The cursor therefore stops at 10, not 100. This bug is kept deliberately. Delay(50) runs between iterations, and Stop runs at the end.
#[test]
fn move_cursor_with_wait_stops_at_the_first_step() {
    let e = env();
    e.sup.st.borrow_mut().user_input_count = 1;
    let po = CommandParameterSet::new();
    e.sup.move_cursor_to_position(100, 0, 10.0, true, &*po);
    assert_eq!(
        take(&e.log),
        [
            "timer start",
            "timer restart",
            "mouse 13 10 0 0 0",
            "timer delay 50",
            "timer restart",
            "mouse 13 10 0 0 0",
            "timer stop",
        ]
    );
    assert_eq!(status(&po), None, "with wait the status is not touched");
    assert_eq!(e.canvas.pos.get(), (10, 0));
    // The cursor does not follow (no message): the distance from the unchanged cursor to the
    // overwritten target equals the step, which ends the loop as well.
    e.sup.st.borrow_mut().user_input_count = 0;
    e.canvas.pos.set((0, 0));
    e.sup.move_cursor_to_position(100, 0, 10.0, true, &*po);
    assert_eq!(take(&e.log), ["timer start", "timer restart", "timer delay 50", "timer restart", "timer stop"]);
}

/// `ConvertKeyStringToValue` branches: a single alphanumeric character gives c - 32 after lowercasing (digits too). "0x" prefix means hex, and digits are parsed with atoi.
/// Names are matched with `find` in table order, so "pageup" is checked before "up" and "back" matches inside "backspace". One-byte names only match at position 0. "f<digit>" gives 111 + n. "numpad" erases the first 6 bytes and decides by the rest.
#[test]
fn convert_key_string_branches() {
    let conv = |s: &str| WinCommandSystemSupport::convert_key_string_to_value(&mut EngineString::from_str(s));
    let cases: &[(&str, i32)] = &[
        ("a", 65),
        ("Z", 90),
        ("5", 21),
        (" q ", 81),
        ("0x1F", 31),
        ("123", 123),
        ("", 0),
        ("  42  ", 42),
        ("NumLock", 144),
        ("backspace", 8),
        ("Enter", 13),
        ("esc", 27),
        ("pageup", 33),
        ("up", 38),
        ("F1", 112),
        ("f12", 123),
        ("fx", 0),
        ("numpad5", 5),
        ("numpad *", 106),
        ("numpad.", 110),
        ("numpad/", 111),
        ("numpad", 0),
        ("xnumpad5", 0),
        ("`", 192),
        ("?", 191),
        ("1a", 0),
        ("help", 47),
        ("printscreen", 44),
    ];
    for &(s, v) in cases {
        assert_eq!(conv(s), v, "{s:?}");
    }
    // Trim + MakeLower change the caller's string.
    let mut s = EngineString::from_str("  ESC ");
    WinCommandSystemSupport::convert_key_string_to_value(&mut s);
    assert_eq!(s.as_str(), "esc");
}

/// `DoMessage` `WinMessageBox`: MsgBox(text, title, flags, bool, 0); no status.
#[test]
fn do_message_box() {
    let e = env();
    let po = send(&e.sup, <msg::Box as MessageId>::ID, &[V::S("text"), V::S("title"), V::U(3), V::B(true)]);
    assert_eq!(take(&e.log), ["msgbox text title 3 1 0"]);
    assert_eq!(status(&po), None);
}

/// `GZWinClickButton`: status 2; a WinBtnInterface gets `PostMessageToTarget` 7 then 10 at its centre,
/// then status 0. Not a button or no window: status stays 2.
#[test]
fn do_click_button() {
    let e = env();
    let po = send(&e.sup, CLICK, &[V::U(9), V::U(0)]);
    assert_eq!(take(&e.log), ["qi 9 0x8810", "post 9 7 20 10 0", "post 9 10 20 10 0"]);
    assert_eq!(status(&po), Some(0));
    let po = send(&e.sup, CLICK, &[V::U(5), V::U(0)]);
    assert_eq!(take(&e.log), ["qi 5 0x8810"]);
    assert_eq!(status(&po), Some(2));
    let po = send(&e.sup, CLICK, &[V::U(99), V::U(0)]);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
    assert_eq!(status(&po), Some(2));
}

/// `WinShowWindow` / `WinSetWindowText` / `WinMoveWindow` / `WinDestroyWindow`: status 2,
/// the call on the window, status 0; no window: 2.
#[test]
fn do_window_edits() {
    let e = env();
    let po = send(&e.sup, SHOW, &[V::U(5), V::U(0), V::B(true)]);
    assert_eq!((take(&e.log), status(&po)), (vec!["show 5".to_string()], Some(0)));
    let po = send(&e.sup, SHOW, &[V::U(5), V::U(0), V::B(false)]);
    assert_eq!((take(&e.log), status(&po)), (vec!["hide 5".to_string()], Some(0)));
    let po = send(&e.sup, TEXT, &[V::U(9), V::U(5), V::S("hello")]);
    assert_eq!((take(&e.log), status(&po)), (vec!["caption 9 hello".to_string()], Some(0)));
    let po = send(&e.sup, MOVE_WIN, &[V::U(5), V::U(0), V::I(-3), V::I(7)]);
    assert_eq!((take(&e.log), status(&po)), (vec!["move 5 -3 7".to_string()], Some(0)));
    let po = send(&e.sup, DESTROY, &[V::U(11), V::U(0)]);
    assert_eq!((take(&e.log), status(&po)), (vec!["destroy 11".to_string()], Some(0)));
    for ty in [SHOW, TEXT, MOVE_WIN, DESTROY] {
        let po = send(&e.sup, ty, &[V::U(99), V::U(0), V::B(true), V::I(0)]);
        assert_eq!((take(&e.log).len(), status(&po)), (0, Some(2)), "{ty:#x}");
    }
}

/// The two types `DoMessage` handles without subscribing them (0xcbb153e3, 0x2bb153d0) set
/// status 2; any other type does nothing. Both return true.
#[test]
fn do_other_types() {
    let e = env();
    assert_eq!(status(&send(&e.sup, 0xcbb153e3, &[])), Some(2));
    assert_eq!(status(&send(&e.sup, 0x2bb153d0, &[])), Some(2));
    assert_eq!(status(&send(&e.sup, 0x12345678, &[])), None);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
}

/// `GZWinIsWindowPresent`: 0 when `GetWindow` finds it, else 2.
#[test]
fn do_is_window_present() {
    let e = env();
    assert_eq!(status(&send(&e.sup, PRESENT, &[V::U(9), V::U(5)])), Some(0));
    assert_eq!(status(&send(&e.sup, PRESENT, &[V::U(9), V::U(12)])), Some(2));
}

/// `WinCreateWindow`: key {0, 0x96a006b0, param 2} under the main window or the parent ID;
/// "Modal" anywhere (ID -2) runs `DoModalWin` (cut to 32 bits) and, without "`NoDestroy`",
/// `DestroyWindow`; result param 0 = the modal code (0 when not modal), status 0. Missing
/// main window, parent or created window: status 2.
#[test]
fn do_create_window() {
    let e = env();
    *e.fw.created.borrow_mut() = Some(win(40, 0, 0, "", &e.log));
    let po = send(&e.sup, CREATE, &[V::U(40), V::U(0), V::U(0x1234)]);
    assert_eq!(take(&e.log), ["create 0x0 0x96a006b0 0x1234 1 40"]);
    assert_eq!(status(&po), Some(0));
    assert_eq!(po.get_parameter(0).map(|v| v.get_val_sint32_2()), Some(0));

    let po = send(&e.sup, CREATE, &[V::U(40), V::U(5), V::U(0x1234), V::S("modal")]);
    assert_eq!(take(&e.log), ["create 0x0 0x96a006b0 0x1234 5 40", "modal 40", "destroy 40"]);
    assert_eq!(po.get_parameter(0).map(|v| v.get_val_sint32_2()), Some(7));
    assert_eq!(status(&po), Some(0));

    let po = send(&e.sup, CREATE, &[V::U(40), V::U(0), V::U(1), V::S("Modal"), V::S("NoDestroy")]);
    assert_eq!(take(&e.log), ["create 0x0 0x96a006b0 0x1 1 40", "modal 40"]);
    assert_eq!(status(&po), Some(0));

    let po = send(&e.sup, CREATE, &[V::U(40), V::U(77), V::U(1)]);
    assert_eq!((take(&e.log).len(), status(&po)), (0, Some(2)));
    *e.fw.created.borrow_mut() = None;
    take(&e.log);
    let po = send(&e.sup, CREATE, &[V::U(40), V::U(0), V::U(1)]);
    assert_eq!(take(&e.log), ["create 0x0 0x96a006b0 0x1 1 40"]);
    assert_eq!((status(&po), po.get_parameter(0).is_none()), (Some(2), true));
    *e.sup.main_window.borrow_mut() = None;
    let po = send(&e.sup, CREATE, &[V::U(40), V::U(0), V::U(1)]);
    assert_eq!((take(&e.log).len(), status(&po)), (0, Some(2)));
}

/// `WinSelectListboxItem`: WinListBoxInterface SetSelection(param 2, true); else WinGrid
/// SetSelection(param 3, param 2) (swapped); status 0. Neither: 2.
#[test]
fn do_select_listbox_item() {
    let e = env();
    let po = send(&e.sup, SELECT, &[V::U(11), V::U(0), V::I(3), V::I(8)]);
    assert_eq!(take(&e.log), ["qi 11 0x4132242b", "list 11 set 3 1"]);
    assert_eq!(status(&po), Some(0));
    let po = send(&e.sup, SELECT, &[V::U(12), V::U(0), V::I(4), V::I(6)]);
    assert_eq!(take(&e.log), ["qi 12 0x4132242b", "qi 12 0xdaa6b9be", "grid 12 set 6 4"]);
    assert_eq!(status(&po), Some(0));
    let po = send(&e.sup, SELECT, &[V::U(5), V::U(0), V::I(4), V::I(6)]);
    assert_eq!(take(&e.log), ["qi 5 0x4132242b", "qi 5 0xdaa6b9be"]);
    assert_eq!(status(&po), Some(2));
}

/// `WinEnableUserInput`: param 0 the bool; "keyboard" in 1 or 2 = keyboard; "cursor" or
/// "mouse" in 1 or 2 = cursor.
#[test]
fn do_enable_user_input() {
    let e = env();
    send(&e.sup, ENABLE, &[V::B(true), V::S("Keyboard")]);
    assert_eq!((e.sup.user_input_count(), take(&e.log)), (1, vec!["emulate 1".to_string()]));
    send(&e.sup, ENABLE, &[V::B(true), V::S("x"), V::S("mouse")]);
    assert_eq!(e.sup.user_input_count(), 2);
    send(&e.sup, ENABLE, &[V::B(false), V::S("cursor")]);
    assert_eq!(e.sup.user_input_count(), 1);
    send(&e.sup, ENABLE, &[V::B(false), V::S("nothing"), V::S("else")]);
    assert_eq!(e.sup.user_input_count(), 1);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
}

/// `WinGenerateInputEvent`: type and action by name; key/cursorKey/char take param 2 as an
/// int, or `ConvertKeyStringToValue` of its string when 0, and param 3 always through
/// `ConvertKeyStringToValue`; the other types pass 0 as the second value (the original's
/// cursorMove therefore always moves to y = 0). Modifiers in params 4..6: "con" = 2,
/// "shi" = 1, "alt" = 4 (Find at 0, case ignored).
#[test]
fn do_generate_input_event() {
    let e = env();
    send(&e.sup, GEN, &[V::S("key"), V::S("stroke"), V::S("a"), V::S(""), V::S("Shift")]);
    assert_eq!(take(&e.log), ["key 5 65 1", "key 4 65 1", "key 6 65 1"]);
    send(&e.sup, GEN, &[V::S("KEY"), V::S("down"), V::I(13), V::S(""), V::S("control"), V::S("alt")]);
    assert_eq!(take(&e.log), ["key 5 13 6"]);
    send(&e.sup, GEN, &[V::S("key"), V::S("stroke"), V::S("q"), V::S("w")]);
    assert_eq!(take(&e.log), ["key 5 81 0", "key 4 87 0", "key 6 81 0"]);
    e.sup.st.borrow_mut().user_input_count = 1;
    send(&e.sup, GEN, &[V::S("cursorMove"), V::S("move"), V::I(30), V::I(40)]);
    assert_eq!(take(&e.log), ["mouse 13 30 0 0 0"]);
    e.canvas.pos.set((5, 6));
    send(&e.sup, GEN, &[V::S("cursorWheel"), V::S("move"), V::I(-120), V::I(0), V::S("con")]);
    assert_eq!(take(&e.log), ["mouse 14 5 6 2 -120"]);
    send(&e.sup, GEN, &[V::S("cursorKey"), V::S("up"), V::I(1), V::S("")]);
    assert_eq!(take(&e.log), ["mouse 7 5 6 0 0"]);
    send(&e.sup, GEN, &[V::S("bogus"), V::S("stroke"), V::I(1), V::S("")]);
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
}

/// `WinMoveCursorToPosition` (x, y, speed, wait) and `WinMoveCursorToWindow` (the window
/// centre in screen coordinates; status 0 written after `MoveCursorToPosition`).
#[test]
fn do_move_cursor_commands() {
    let e = env();
    e.sup.st.borrow_mut().user_input_count = 1;
    let po = send(&e.sup, MOVE_CURSOR, &[V::I(100), V::I(0), V::F(10.0), V::B(false)]);
    assert_eq!(take(&e.log), ["timer start", "timer restart", "mouse 13 10 0 0 0"]);
    assert_eq!(status(&po), Some(1));
    e.canvas.pos.set((0, 0));
    let po = send(&e.sup, CURSOR_TO_WIN, &[V::U(5), V::U(0), V::F(10.0), V::B(false)]);
    // Centre (20, 10) -> screen (120, 210); one step of 10 from (0, 0).
    assert_eq!(take(&e.log), ["timer restart", "mouse 13 4 8 0 0"]);
    assert_eq!(status(&po), Some(0));
    let po = send(&e.sup, CURSOR_TO_WIN, &[V::U(99), V::U(0), V::F(10.0), V::B(false)]);
    assert_eq!((take(&e.log).len(), status(&po)), (0, Some(2)));
}

/// `WinWaitForWindow`: without wait, status 1 when missing (nothing when present); with
/// wait, GameDelay(100, true) until `GetWindow` finds it.
#[test]
fn do_wait_for_window() {
    let e = env();
    assert_eq!(status(&send(&e.sup, WAIT, &[V::U(9), V::U(0), V::B(false)])), None);
    assert_eq!(status(&send(&e.sup, WAIT, &[V::U(50), V::U(0), V::B(false)])), Some(1));
    assert_eq!(take(&e.log), [] as [std::string::String; 0]);
    *e.fw.appear.borrow_mut() = Some(win(50, 0, 0, "", &e.log));
    let po = send(&e.sup, WAIT, &[V::U(50), V::U(0), V::B(true)]);
    assert_eq!(take(&e.log), ["gamedelay 100 1", "gamedelay 100 1"]);
    assert_eq!(status(&po), None);
    assert!(e.main.get_child_window_from_id_recursive(50).is_some());
}

/// A message that is not a command (no GetVoid1/GetVoid2 face) is refused loudly where the
/// original would read garbage.
#[test]
#[should_panic(expected = "not a command message")]
fn do_message_rejects_non_command_messages() {
    let e = env();
    let msg: MessageRef = framework::message2::StandardMessage::new();
    msg.set_type(<msg::Box as MessageId>::ID);
    framework::message2::MessageTarget2Interface::do_message(&*e.sup, &msg);
}

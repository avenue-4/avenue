//! A real `Window` modal dialog (a message box through `MsgBox`) run by the framework: the window manager is a system service ticking in the framework, the platform queue is the framework's event pump, and the modal loop pumps it and calls the framework's `OnIdle`.
//! The window manager is registered as a system service with id -1541979042, priority 1250000 and tick priority 5000001. Start-up adds it, and its Init adds it to the framework tick list.
//! The modal entry point sends begin-modal, runs the loop, calls the framework's `OnIdle` once, then sends end-modal.
//! The modal loop pumps SDL events. Events of type 0x8000 are ignored; other events go to the framework's event handler. Only code 0x700 events are checked: an end-modal for this window stops peeking. After peeking, `OnIdle` runs before the loop condition, so the turn that sees the end-modal still idles.
//! The framework's own run loop pumps and handles events, then calls `OnIdle`. Its event handler ignores type 0x8000 events.
//! `OnIdle` calls `OnTick` on every tick service once per call, in list order, and re-entrant calls are allowed.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_base::{Framework, Service, ServiceRef};
use av_win::controls::msg_box::{self, WinMsgBoxInterface, button, style};
use av_win::ids;
use av_win::message::{Message, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{self, CanvasEvent, WinEventQueue};
use av_win::rz::MessageTarget;
use av_win::services;
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;
use framework::cast::*;

type Log = Rc<RefCell<Vec<String>>>;

struct World {
    fw: Rc<Framework>,
    wm: Rc<WindowManager>,
    canvas: Rc<WinEventQueue>,
    log: Log,
    /// The message server keeps its targets weakly.
    _ms_target: Rc<dyn MessageTarget>,
}

/// The framework first (the window manager's Init reads it), then `Window` as
/// the `Window` director starts it, then the canvas as the framework's pump.
fn world() -> World {
    let fw = Framework::new();
    let (wm, _gs) = testing::setup(800, 600);
    let wcm = services::wcm().unwrap();
    let f: Rc<dyn av_win::draw::FontInterface> = RecFont::new(6, 12);
    wcm.set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(f));
    let f: Rc<dyn av_win::draw::FontInterface> = RecFont::new(6, 12);
    wcm.set_system_font(av_win::ctrl_mgr::sys::FONT_BUTTON, Some(f));
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    platform::install_event_pump(&fw, &canvas);
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let ms = services::ms().unwrap();
    let t: Rc<dyn MessageTarget> = Rc::new(MsLog(log.clone()));
    ms.add_notification(&t, ids::MSG_BEGIN_MODAL);
    ms.add_notification(&t, ids::MSG_END_MODAL);
    World { fw, wm, canvas, log, _ms_target: t }
}

struct MsLog(Log);

impl MessageTarget for MsLog {
    fn do_message(&self, m: &mut Message) -> bool {
        let what = if m.msg_type == ids::MSG_BEGIN_MODAL { "begin" } else { "end" };
        self.0.borrow_mut().push(format!("ms {what} nest={}", m.p3));
        true
    }
}

/// What a tick service does on its next tick.
type TickAction = Box<dyn Fn(&Probe, u32)>;

/// A ticking service that logs every tick with the modal nesting and the
/// pump depth it runs at, and runs an action.
struct Probe {
    w: Rc<WorldRefs>,
    name: &'static str,
    action: RefCell<Option<TickAction>>,
}

struct WorldRefs {
    fw: Rc<Framework>,
    wm: Rc<WindowManager>,
    canvas: Rc<WinEventQueue>,
    log: Log,
}

impl Probe {
    fn new(w: &World, name: &'static str) -> Rc<Probe> {
        let refs =
            Rc::new(WorldRefs { fw: w.fw.clone(), wm: w.wm.clone(), canvas: w.canvas.clone(), log: w.log.clone() });
        Rc::new(Probe { w: refs, name, action: RefCell::new(None) })
    }
}

impl Service for Probe {
    fn service_id(&self) -> u32 {
        0x7E57_0000 + self.name.len().trunc::<u32>()
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        0
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _running: bool) {}
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn on_tick(&self, n: u32) -> bool {
        self.w.log.borrow_mut().push(format!(
            "{} tick {n} nest={} pump={}",
            self.name,
            self.w.wm.get_modal_nest_count(),
            self.w.canvas.pump_depth()
        ));
        // The action can re-enter this tick (a modal loop): run it outside
        // the borrow.
        let a = self.action.borrow_mut().take();
        if let Some(a) = a {
            a(self, n);
            let mut slot = self.action.borrow_mut();
            if slot.is_none() {
                *slot = Some(a);
            }
        }
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

/// A window whose left-button handler opens a message box.
struct Opener {
    win: Window,
    log: Log,
    result: Cell<Option<i32>>,
}

impl WinInterface for Opener {
    av_win::impl_win_plumbing!(win);

    fn on_mouse_down_l(&self, _x: i32, _y: i32, _f: u32) -> bool {
        self.log.borrow_mut().push("opener down: GZMsgBox".into());
        let wm = services::wm().unwrap();
        let r = wm.msg_box("Quit?", "Opener", style::OK_CANCEL);
        self.log.borrow_mut().push(format!("opener down: returned {r:#x}"));
        self.result.set(Some(r));
        true
    }
}

fn center(w: &WinRef) -> (i32, i32) {
    let a = w.get_area_absolute();
    ((a.left + a.right) / 2, (a.top + a.bottom) / 2)
}

fn click(canvas: &WinEventQueue, (x, y): (i32, i32)) {
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x, y, key_flags: 0, wheel: 0 });
}

#[test]
fn the_window_manager_is_a_framework_service() {
    let w = world();
    let s = w.fw.get_system_service(ids::SERVICE_GZWIN_MGR).expect("registered by OnStart");
    let me: ServiceRef = w.wm.clone();
    assert!(Rc::ptr_eq(&s, &me));
    assert_eq!(s.service_id(), (-1541979042i32).cast_unsigned());
    assert_eq!(s.service_priority(), 1_250_000);
    assert_eq!(s.service_tick_priority(), 5_000_001);
    assert!(Rc::ptr_eq(&w.wm.framework().unwrap(), &w.fw));
    // A second system-service registration is refused.
    assert!(!w.fw.add_system_service(w.wm.clone()));
    // Init adds it to the tick list, so each framework tick processes the posted messages.
    let log = Rc::new(RefCell::new(Vec::new()));
    let r = Rec::new("r", &log);
    assert!(w.wm.get_main_window().unwrap().child_add(&as_ref(&r)));
    let target: WinRef = r.clone();
    w.wm.post_message_to_target(Some(&target), Message::new(msg::COMMAND, 7, 8, 0));
    assert_eq!(w.wm.posted_count(), 1);
    w.fw.on_idle();
    assert_eq!(w.wm.posted_count(), 0);
    assert_eq!(log.borrow().as_slice(), ["r:cmd(7,8)"]);
    // The pre-app init band starts it (priority 1250000 >= -1999999).
    w.fw.pre_app_init();
    assert!(w.wm.is_service_running());
}

/// Start-up installs a hook on the director object at offset 8, then registers the window manager and the control manager as system services. The control manager uses priority and tick priority 0 (id -1027413233), and its Init does not add it to the tick list.
#[test]
fn on_start_adds_the_director_hook_and_the_control_manager() {
    let w = world();
    let cm = services::wcm().unwrap();
    let s = w.fw.get_system_service((-1027413233i32).cast_unsigned()).expect("control manager registered by OnStart");
    assert_eq!(s.service_id(), ids::SERVICE_GZWIN_CTRL_MGR);
    assert_eq!(s.service_priority(), 0);
    assert_eq!(s.service_tick_priority(), 0);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&s), Rc::as_ptr(&cm)));
    // The framework's PreAppInit band starts both managers.
    assert!(!s.is_service_running());
    w.fw.pre_app_init();
    assert!(s.is_service_running());
    // `OnTick` and `OnIdle` use the default system-service implementations.
    assert!(s.on_tick(0) && s.on_idle(0));
    // The director is already a hook: AddHook refuses the same object.
    assert!(!w.fw.add_hook(av_win::com::director_hooks()));
    // Its hooks return true and do nothing.
    assert!(w.fw.hook_pre_framework_init() && w.fw.hook_pre_app_init() && w.fw.hook_post_app_init());
    // A second OnStart adds nothing new (duplicate IDs, same hook).
    let n = w.fw.services_ascending().len();
    av_win::com::on_start();
    assert_eq!(w.fw.services_ascending().len(), n);
}

/// A click in `Run` opens a message box from the click handler. The modal
/// loop pumps the same queue and idles the framework: every tick service
/// (the window manager first, it was added by its Init) runs inside the
/// handler. Clicking OK posts the button's activation; the manager's tick
/// delivers it to the box, which posts `EndModal` as a private event; the next
/// pump reads it, the loop idles once more, `DoModalWin` idles once more, and
/// only then the handler returns, inside Run's pump, before Run's own idle.
#[test]
fn a_message_box_opened_from_a_click_handler_runs_framework_ticks() {
    let w = world();
    let main = w.wm.get_main_window().unwrap();
    let opener = finish_new(Opener { win: Window::new(), log: w.log.clone(), result: Cell::new(None) });
    opener.set_area(10, 10, 60, 40);
    let ow: WinRef = opener.clone();
    assert!(main.child_add(&ow));
    let probe = Probe::new(&w, "probe");
    let opener2 = opener.clone();
    *probe.action.borrow_mut() = Some(Box::new(move |p: &Probe, _n| {
        let wm = &p.w.wm;
        if let Some(m) = wm.get_modal_win() {
            // First tick inside the modal loop: click OK.
            if !p.w.log.borrow().iter().any(|s| s == "click OK") {
                let b = msg_box::as_msg_box(&*m).unwrap();
                let ok = b.get_default_button().unwrap();
                assert_eq!(ok.get_id(), button::OK);
                p.w.log.borrow_mut().push("click OK".into());
                click(&p.w.canvas, center(&ok));
            }
        } else if opener2.result.get().is_some() {
            p.w.fw.quit(0);
        }
    }));
    let ps: ServiceRef = probe.clone();
    w.fw.add_to_tick(ps);
    // The click Run's pump reads first.
    click(&w.canvas, (20, 20));
    w.fw.run();
    assert_eq!(opener.result.get(), Some(button::OK.cast_signed()));
    let log = w.log.borrow().clone();
    assert_eq!(
        log,
        [
            // Run's pump (depth 1) → SDLHandleEvent → the handler.
            "opener down: GZMsgBox",
            "ms begin nest=0",
            // Modal loop turn 1: its pump reads the mouse up (outside the box:
            // dropped), then OnIdle ticks inside Run's pump.
            "probe tick 0 nest=1 pump=1",
            "click OK",
            // Turn 2: the clicks reach the button, which posts its activation;
            // the manager ticks first and delivers it: the box posts EndModal.
            "probe tick 1 nest=1 pump=1",
            // Turn 3: the pump reads EndModal (0x8000/0x700); OnIdle still runs.
            "probe tick 2 nest=1 pump=1",
            // The modal entry point calls the framework's `OnIdle` after the nest count has been decremented.
            "probe tick 3 nest=0 pump=1",
            "ms end nest=0",
            "opener down: returned 0x5301814a",
            // Back in Run: its own OnIdle, outside any pump.
            "probe tick 4 nest=0 pump=0",
        ]
    );
    assert!(w.wm.get_modal_win().is_none());
    assert_eq!(main.get_child_count(), 1, "the box was removed again");
}

/// A message box opened from a tick (inside Run's OnIdle): the modal loop's
/// `OnIdle` ticks every tick service again, the one that opened it included,
/// as in the scenario "modal" recorded from the original framework (the
/// opener ticked again inside its own tick, and the services after it get the
/// outer tick only once the modal loop has returned). Return ends it through
/// the queue.
#[test]
fn a_message_box_opened_from_a_tick_ticks_its_opener_again() {
    let w = world();
    let opener = Probe::new(&w, "opener");
    let other = Probe::new(&w, "other");
    let result = Rc::new(Cell::new(None::<i32>));
    let r2 = result.clone();
    *opener.action.borrow_mut() = Some(Box::new(move |p: &Probe, n| {
        if n == 0 {
            p.w.log.borrow_mut().push("opener: GZMsgBox".into());
            let r = p.w.wm.msg_box("Text", "Caption", style::OK);
            p.w.log.borrow_mut().push(format!("opener: returned {r:#x}"));
            r2.set(Some(r));
        } else if r2.get().is_some() && p.w.wm.get_modal_win().is_none() {
            p.w.fw.quit(0);
        }
    }));
    *other.action.borrow_mut() = Some(Box::new(|p: &Probe, n| {
        if p.w.wm.get_modal_win().is_some() && n == 1 {
            p.w.canvas.push(CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::RETURN, key_flags: 0, repeat: 1 });
        }
    }));
    let (a, b): (ServiceRef, ServiceRef) = (opener.clone(), other.clone());
    w.fw.add_to_tick(a);
    w.fw.add_to_tick(b);
    w.fw.run();
    assert_eq!(result.get(), Some(button::OK.cast_signed()));
    let log = w.log.borrow().clone();
    assert_eq!(
        log,
        [
            "opener tick 0 nest=0 pump=0",
            "opener: GZMsgBox",
            "ms begin nest=0",
            // Modal turn 1: the opener is ticked again from inside its tick
            // (its action is out while it runs), then the other service.
            "opener tick 1 nest=1 pump=0",
            "other tick 1 nest=1 pump=0",
            // Turn 2: Return goes to the box (the focus), which posts EndModal
            // at once; the same peek loop reads it and stops. OnIdle runs.
            "opener tick 2 nest=1 pump=0",
            "other tick 2 nest=1 pump=0",
            // DoModalWin's OnIdle.
            "opener tick 3 nest=0 pump=0",
            "other tick 3 nest=0 pump=0",
            "ms end nest=0",
            "opener: returned 0x5301814a",
            // The rest of Run's first OnIdle: the other service gets tick 0.
            "other tick 0 nest=0 pump=0",
            // Run's next turn.
            "opener tick 4 nest=0 pump=0",
            "other tick 4 nest=0 pump=0",
        ]
    );
}

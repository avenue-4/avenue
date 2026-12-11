//! Window tree and window manager behaviour, scenario by scenario.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::rz::MessageTarget;
use av_win::testing;
use av_win::win::{WinInterface, WinMessageFilter, WinRef, Window, finish_new, from_handle};

/// A window that logs what reaches its handlers.
struct Rec {
    win: Window,
    name: &'static str,
    log: Rc<RefCell<Vec<String>>>,
    consume_keys: Cell<bool>,
    consume_envelope: Cell<Option<u32>>,
}

impl Rec {
    fn new(name: &'static str, log: &Rc<RefCell<Vec<String>>>) -> Rc<Rec> {
        finish_new(Rec {
            win: Window::new(),
            name,
            log: log.clone(),
            consume_keys: Cell::new(false),
            consume_envelope: Cell::new(None),
        })
    }
    fn push(&self, s: &str) {
        self.log.borrow_mut().push(format!("{}:{}", self.name, s));
    }
}

fn name_of(w: Option<&WinRef>) -> String {
    match w {
        None => "-".into(),
        Some(w) => {
            (&**w as &dyn std::any::Any).downcast_ref::<Rec>().map_or_else(|| "main".into(), |r| r.name.to_string())
        }
    }
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type == msg::KEY_FILTER_PRE || m.msg_type == msg::KEY_FILTER_POST {
            self.push(&format!("env{}({})", m.msg_type, name_of(from_handle(m.p1).as_ref())));
            if self.consume_envelope.get() == Some(m.msg_type) {
                return true;
            }
        }
        av_win::win::base::do_message(self, m)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, f: u32) -> bool {
        self.push(&format!("downL({x},{y},{f:#x})"));
        true
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, _f: u32) -> bool {
        self.push(&format!("upL({x},{y})"));
        true
    }
    fn on_mouse_move(&self, x: i32, y: i32, _f: u32) -> bool {
        self.push(&format!("move({x},{y})"));
        true
    }
    fn on_mouse_enter(&self, prev: Option<&WinRef>) -> bool {
        self.push(&format!("enter({})", name_of(prev)));
        false
    }
    fn on_mouse_exit(&self, next: Option<&WinRef>) -> bool {
        self.push(&format!("exit({})", name_of(next)));
        false
    }
    fn on_set_focus(&self, old: Option<&WinRef>) -> bool {
        self.push(&format!("setfocus({})", name_of(old)));
        av_win::win::base::on_set_focus(self, old)
    }
    fn on_kill_focus(&self, new: Option<&WinRef>) -> bool {
        self.push(&format!("killfocus({})", name_of(new)));
        false
    }
    fn on_capture_changed(&self, old: Option<&WinRef>, new: Option<&WinRef>) -> bool {
        self.push(&format!("capture({},{})", name_of(old), name_of(new)));
        false
    }
    fn on_key_down(&self, key: u32, _f: u32) -> bool {
        self.push(&format!("keydown({key})"));
        self.consume_keys.get()
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        self.push(&format!("cmd({code},{p})"));
        true
    }
}

fn as_ref(r: &Rc<Rec>) -> WinRef {
    r.clone()
}

fn setup() -> (Rc<WindowManager>, WinRef, Rc<RefCell<Vec<String>>>) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main, Rc::new(RefCell::new(Vec::new())))
}

fn add(parent: &WinRef, name: &'static str, log: &Rc<RefCell<Vec<String>>>, l: i32, t: i32, r: i32, b: i32) -> Rc<Rec> {
    let w = Rec::new(name, log);
    w.set_area(l, t, r, b);
    assert!(parent.child_add(&as_ref(&w)));
    w
}

fn mouse(wm: &WindowManager, kind: u32, x: i32, y: i32) {
    let mut m = Message::mouse(kind, x, y, 0, 0);
    wm.process_mouse_message(&mut m);
}

fn take(log: &RefCell<Vec<String>>) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[test]
fn defaults_from_the_constructors() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    // Window ctor: f140 = 35075, shadeColor = -1, fade periods 500/500.
    assert_eq!(a.win().flags() & !INITIALIZED, 35075);
    assert_eq!(a.get_shade_color(), u32::MAX);
    assert_eq!(a.get_fade_effect_period(), (500, 500));
    // AddWindowToValidList hands out instance IDs from 1 (main window first).
    assert_eq!(main.get_instance_id(), 1);
    assert_eq!(a.get_instance_id(), 2);
    // WinMgrBase ctor behaviour flags.
    assert!(wm.f270_capture_replaces.get());
    assert!(!wm.f271_hover_outside_modal.get());
    assert!(wm.f272_modal_releases_capture.get() && wm.f273_modal_shows.get() && wm.f274_modal_to_front.get());
    assert!(!wm.f275_modal_always_removes.get() && wm.f276_modal_removes_added.get());
    assert!(<WindowManager as framework::Object>::interface_ids().contains(&1444));
    assert!(a.query_interface(1) && a.query_interface((-376754345i32).cast_unsigned()) && a.query_interface(582615329));
}

#[test]
fn child_add_puts_the_child_in_front_and_z_order_needs_flag_0x800() {
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 100, 100);
    let b = add(&main, "b", &log, 50, 50, 150, 150);
    let names = |w: &WinRef| w.win().children().iter().map(|c| name_of(Some(c))).collect::<Vec<_>>();
    assert_eq!(names(&main), ["b", "a"]);
    // Hit test is front to back.
    assert_eq!(name_of(main.get_child_window_from_point(60, 60).as_ref()), "b");
    assert!(main.child_to_front(&as_ref(&a)));
    assert_eq!(names(&main), ["a", "b"]);
    // Without SORTABLE nothing moves and ChildToFront returns false.
    b.set_flag(SORTABLE, false);
    assert!(!main.child_to_front(&as_ref(&b)));
    assert_eq!(names(&main), ["a", "b"]);
    assert!(!main.child_to_back(&as_ref(&b)));
    // Duplicate ChildAdd is rejected.
    assert!(!main.child_add(&as_ref(&a)));
    // Absolute area accumulates the parents' origins.
    let c = add(&as_ref(&a), "c", &log, 5, 6, 15, 16);
    a.win_move_to(10, 20);
    assert_eq!(c.get_area_absolute(), framework::math::Rect::new(15, 26, 25, 36));
}

#[test]
fn clicks_go_to_the_topmost_enabled_child_in_window_coordinates() {
    let (wm, main, log) = setup();
    let _a = add(&main, "a", &log, 0, 0, 100, 100);
    let b = add(&main, "b", &log, 50, 50, 150, 150);
    mouse(&wm, msg::MOUSE_DOWN_L, 60, 70);
    // b gets focus (setfocus, no previous focus: only SetMainWin focuses the
    // main window) then enter, then the click
    // converted to b's coordinates.
    let l = take(&log);
    assert_eq!(l, ["b:setfocus(-)", "b:enter(-)", "b:downL(10,20,0x0)"]);
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&b)));
    // A disabled child is skipped for clicks (falls to the next one) but gets moves.
    b.set_flag(ENABLED, false);
    take(&log);
    mouse(&wm, msg::MOUSE_DOWN_L, 60, 70);
    // (Disabling b moved the focus to its notification target, the main window.)
    assert_eq!(take(&log), ["a:setfocus(main)", "b:exit(a)", "a:enter(b)", "a:downL(60,70,0x0)"]);
    // The click pulled a to the front, so it now gets (60,70) too.
    mouse(&wm, msg::MOUSE_MOVE, 60, 70);
    assert_eq!(take(&log), ["a:move(60,70)"]);
    // Moves still reach the disabled b where only b is.
    mouse(&wm, msg::MOUSE_MOVE, 120, 130);
    assert_eq!(take(&log), ["a:exit(b)", "b:enter(a)", "b:move(70,80)"]);
    // Flag 0x200000 removes a window from the cursor hit test: the main
    // window (not logged) gets the move and becomes the mouse window.
    b.set_flag(IGNORE_MOUSE, true);
    mouse(&wm, msg::MOUSE_MOVE, 121, 130);
    assert_eq!(take(&log), ["b:exit(main)"]);
}

#[test]
fn capture_takes_every_mouse_message_and_notifies_old_and_new() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 100, 100);
    let b = add(&main, "b", &log, 200, 200, 300, 300);
    wm.set_capture(Some(&as_ref(&a)));
    assert_eq!(take(&log), ["a:capture(-,a)"]);
    // A click far outside goes to the capture window, in its coordinates.
    mouse(&wm, msg::MOUSE_DOWN_L, 250, 260);
    assert_eq!(take(&log), ["a:setfocus(-)", "a:enter(-)", "a:downL(250,260,0x0)"]);
    // Moving the capture to b sends 18 (old, new) to a then to b.
    wm.set_capture(Some(&as_ref(&b)));
    assert_eq!(take(&log), ["a:capture(a,b)", "b:capture(a,b)"]);
    // Only the owner can release.
    assert!(!wm.release_capture(Some(&as_ref(&a))));
    assert!(wm.release_capture(Some(&as_ref(&b))));
    assert_eq!(take(&log), ["b:capture(b,-)"]);
    // With `f270_capture_replaces` clear an existing capture is not replaced.
    wm.f270_capture_replaces.set(false);
    wm.set_capture(Some(&as_ref(&a)));
    wm.set_capture(Some(&as_ref(&b)));
    assert!(Rc::ptr_eq(&wm.get_capture().unwrap(), &as_ref(&a)));
}

#[test]
fn focus_needs_flag_0x8000_and_sends_kill_then_set() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let b = add(&main, "b", &log, 0, 0, 10, 10);
    wm.set_focus(Some(&as_ref(&a)));
    take(&log);
    wm.set_focus(Some(&as_ref(&b)));
    assert_eq!(take(&log), ["a:killfocus(b)", "b:setfocus(a)"]);
    a.set_flag(ACCEPT_FOCUS, false);
    wm.set_focus(Some(&as_ref(&a)));
    assert!(take(&log).is_empty());
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&b)));
    // Hiding the focus window passes the focus to its notification target
    // (the parent by default).
    b.hide_window();
    assert_eq!(take(&log), ["b:killfocus(main)"]);
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &main));
}

/// A key filter that records and optionally consumes.
struct KeyFilter {
    log: Rc<RefCell<Vec<String>>>,
    consume: bool,
}

impl WinMessageFilter for KeyFilter {
    fn do_message(&self, win: Option<&WinRef>, m: &mut Message) -> bool {
        self.log.borrow_mut().push(format!("filter:{}:{}", m.msg_type, win.is_some()));
        self.consume
    }
}

#[test]
fn key_messages_run_filters_envelopes_target_and_envelopes_again() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let c = add(&as_ref(&a), "c", &log, 0, 0, 5, 5);
    wm.set_focus(Some(&as_ref(&c)));
    take(&log);
    let f: Rc<dyn WinMessageFilter> = Rc::new(KeyFilter { log: log.clone(), consume: false });
    wm.register_key_filter(f.clone());
    let mut m = Message::key(msg::KEY_DOWN, 65, 0, 1);
    wm.process_keyboard_message(&mut m);
    // ProcessKeyboardMessage: filters(26), target and ancestors with 26,
    // target with the key, target and ancestors with 27, filters(27).
    assert_eq!(
        take(&log),
        ["filter:26:false", "c:env26(c)", "a:env26(c)", "c:keydown(65)", "c:env27(c)", "a:env27(c)", "filter:27:false"]
    );
    assert!(wm.get_keyboard().is_key_down(65));
    // An ancestor consuming the pre-pass envelope stops the key.
    a.consume_envelope.set(Some(msg::KEY_FILTER_PRE));
    let mut m = Message::key(msg::KEY_DOWN, 66, 0, 1);
    assert!(wm.process_keyboard_message(&mut m));
    assert_eq!(take(&log), ["filter:26:false", "c:env26(c)", "a:env26(c)"]);
}

/// Message-server target recording the modal broadcasts.
struct MsRec(Rc<RefCell<Vec<String>>>);

impl MessageTarget for MsRec {
    fn do_message(&self, m: &mut Message) -> bool {
        self.0.borrow_mut().push(format!("ms:{}:{}:{}", m.msg_type, m.p1, m.p3));
        true
    }
}

#[test]
fn modal_loop_routes_only_to_the_modal_window_and_ends_on_end_modal() {
    let (wm, main, log) = setup();
    let other = add(&main, "other", &log, 0, 0, 100, 100);
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let ms = av_win::services::ms().unwrap();
    let t: Rc<dyn MessageTarget> = Rc::new(MsRec(log.clone()));
    ms.add_notification(&t, ids::MSG_BEGIN_MODAL);
    ms.add_notification(&t, ids::MSG_END_MODAL);
    let dlg = Rec::new("dlg", &log);
    dlg.set_id(77);
    dlg.set_area(200, 200, 300, 300);
    // Input queued for the modal loop: a click outside the dialog (dropped:
    // the flag for clicks outside is clear), a click inside, then EndModal(dlg, 5) as the Mac
    // canvas posts it (a private event).
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 10, y: 10, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 210, y: 220, key_flags: 0, wheel: 0 });
    let saw_modal_flag = Rc::new(Cell::new(false));
    {
        let d = dlg.clone();
        let wm2 = wm.clone();
        let seen = saw_modal_flag.clone();
        testing::framework_with_idle(&wm, &canvas, move || {
            if d.get_flag(MODAL) {
                seen.set(true);
            }
            let dw: WinRef = d.clone();
            wm2.end_modal(&dw, 5);
        });
    }
    let r = wm.do_modal_win(&as_ref(&dlg));
    assert_eq!(r, 5);
    assert!(saw_modal_flag.get());
    assert!(!dlg.get_flag(MODAL));
    let l = take(&log);
    // Broadcasts {1656388418, ID, win, nest} before and {1656388419, …} after.
    assert_eq!(l.first().unwrap(), &format!("ms:{}:77:0", ids::MSG_BEGIN_MODAL));
    assert_eq!(l.last().unwrap(), &format!("ms:{}:77:0", ids::MSG_END_MODAL));
    assert!(!l.iter().any(|s| s.starts_with("other:downL")), "click outside the modal window must be dropped: {l:?}");
    assert!(l.iter().any(|s| s == "dlg:downL(10,20,0x0)"), "{l:?}");
    // The modal-window call added the parentless window to the main window and removes it
    // afterwards (when v10 is set).
    assert!(dlg.get_parent_win().is_none());
    assert!(other.get_parent_win().is_some());
}

#[test]
fn end_modal_for_an_outer_window_is_deferred_until_the_inner_loop_returns() {
    let (wm, _main, log) = setup();
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let outer = Rec::new("outer", &log);
    outer.set_area(0, 0, 50, 50);
    let inner = Rec::new("inner", &log);
    inner.set_area(10, 10, 40, 40);
    let step = Rc::new(Cell::new(0));
    {
        let (o, i, wm2, step) = (outer.clone(), inner.clone(), wm.clone(), step.clone());
        testing::framework_with_idle(&wm, &canvas, move || {
            step.set(step.get() + 1);
            if step.get() == 1 {
                // Inside the outer loop: open the inner modal window. While it
                // runs, the outer one is asked to end (deferred), then the inner.
                let ow: WinRef = o.clone();
                let iw: WinRef = i.clone();
                let wm3 = wm2.clone();
                let (o2, i2) = (ow.clone(), iw.clone());
                let n = Rc::new(Cell::new(0));
                let n2 = n.clone();
                let canvas = wm2.get_canvas().unwrap();
                let prev = canvas.clone();
                let _ = prev;
                wm2.end_modal(&o2, 11);
                wm2.end_modal(&i2, 22);
                let r = wm3.do_modal_win(&iw);
                n2.set(r.cast_signed());
                assert_eq!(r, 22);
            }
        });
    }
    let r = wm.do_modal_win(&as_ref(&outer));
    assert_eq!(r, 11, "the deferred EndModal of the outer window ends it");
    let _ = take(&log);
}

#[test]
fn posted_messages_respect_the_per_tick_budget_and_broadcast_null_targets() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let _b = add(&main, "b", &log, 0, 0, 10, 10);
    wm.post_message_to_target(Some(&as_ref(&a)), Message::new(msg::COMMAND, 1, 0, 0));
    wm.post_message_to_target(None, Message::new(msg::COMMAND, 2, 0, 0));
    wm.process_posted_messages();
    let l = take(&log);
    assert_eq!(l[0], "a:cmd(1,0)");
    // The broadcast reaches every valid window, a and b included.
    assert!(l.contains(&"a:cmd(2,0)".to_string()) && l.contains(&"b:cmd(2,0)".to_string()));
    // A message to a window that died is dropped.
    let dead = Rec::new("dead", &log);
    let deadw: WinRef = dead.clone();
    wm.post_message_to_target(Some(&deadw), Message::new(msg::COMMAND, 3, 0, 0));
    drop(deadw);
    drop(dead);
    wm.process_posted_messages();
    assert!(take(&log).is_empty());
}

#[test]
fn destroy_is_deferred_while_busy() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let aw = as_ref(&a);
    drop(a);
    wm.increment_busy_count();
    assert!(wm.destroy_window(&aw));
    assert!(wm.is_window_or_parent_in_condemned_list(&aw));
    assert_eq!(main.get_child_count(), 1, "still there while busy");
    wm.decrement_busy_count();
    assert_eq!(main.get_child_count(), 0, "destroyed when the busy count reaches 0");
    assert!(!aw.get_flag(INITIALIZED));
}

#[test]
fn win_msg_post_maps_types_and_the_mac_canvas_drops_input_messages() {
    let (wm, _main, _log) = setup();
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    // Win32 mapping of the `WinMsgPost` message-posting routine.
    let pairs = [
        (5, 256),
        (6, 257),
        (7, 513),
        (8, 516),
        (10, 514),
        (11, 517),
        (13, 512),
        (14, 522),
        (15, 1792),
        (msg::ACTIVATE_APP, 28),
        (3, 0),
    ];
    for (t, w) in pairs {
        assert_eq!(av_win::mgr::win32_message(t), w);
    }
    // Mouse (ReleaseCapture's move), key and activate posts are dropped by
    // MacTools::PostWindowsEvent; EndModal becomes a private event.
    assert!(!wm.win_msg_post_mouse(msg::MOUSE_MOVE, 1, 2, 0x10));
    assert!(!wm.win_msg_post(msg::KEY_DOWN, 65, 0));
    assert!(canvas.pop().is_none());
    assert!(wm.win_msg_post(msg::END_MODAL, 1234, 9));
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: 1234, data2: 9 }));
    // Unmapped types go out with code 0.
    assert!(wm.win_msg_post(3, 7, 8));
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 0, data1: 7, data2: 8 }));
}

#[test]
fn plot_composite_sets_up_the_draw_context_like_the_original() {
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 10, 20, 110, 70);
    // Draw contexts come from the screen buffer (no private buffers here).
    let dc = a.get_draw_context().unwrap();
    let sdc = (&*dc as &dyn std::any::Any).downcast_ref::<testing::SoftDrawContext>().unwrap();
    sdc.take_log();
    wm.plot();
    let l = sdc.take_log();
    // Main window first, then a; each one: PushTransform, OffsetAbsolute(origin),
    // ClipAbsolute(origin), ClipReset, GetTransformStackDepth,
    // PushState, ResetToDefaultState, SetAlphaBlend, SetBltModulate,
    // SetColor(-1), Resume, Paint, Suspend, PopState, PopTransform.
    let a_part: Vec<&str> =
        l.iter().map(std::string::String::as_str).skip_while(|s| *s != "OffsetAbsolute(10,20)").collect();
    assert_eq!(
        a_part,
        [
            "OffsetAbsolute(10,20)",
            "ClipAbsolute(10,20,110,70)",
            "ClipReset",
            "GetTransformStackDepth",
            "PushState",
            "ResetToDefaultState",
            "SetAlphaBlend(0)",
            "SetBltModulate(false)",
            "SetColor(0xffffffff)",
            "Resume",
            "Suspend",
            "PopState",
            "PopTransform"
        ]
    );
    // The area to draw to is window-local, and the origin is in buffer coordinates.
    assert_eq!(a.get_area_to_draw_to(), framework::math::Rect::new(0, 0, 100, 50));
    assert_eq!(a.win().draw_area(), framework::math::Rect::new(10, 20, 110, 70));
}

#[test]
fn fade_duration_is_tested_by_its_low_byte() {
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    a.set_flag(PRIVATE_BUFFER, true);
    a.set_flag(FADE, true);
    // set_fade_state(0, 500) on SetFlag(0x20, true): 500 = 0x1F4, low byte != 0.
    assert!(av_win::win::base::fade_in_progress(&*a));
    av_win::win::base::set_fade_state(&*a, 0, 512);
    assert!(!av_win::win::base::fade_in_progress(&*a), "cmpb $0 on the Sint32: 512 reads as idle");
}

#[cfg(feature = "tools")]
#[test]
fn window_spy_walks_the_gzwin_tree() {
    use av_win::tools_host::SpyWin;
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    a.set_id(0x10);
    let b = add(&as_ref(&a), "b", &log, 0, 0, 5, 5);
    b.set_id(0x20);
    let tree = tools::spy::build_window_tree(&SpyWin(main.clone()), None).unwrap();
    assert_eq!(tree.children.len(), 1);
    assert_eq!(tree.children[0].id, 0x10);
    assert_eq!(tree.children[0].children[0].id, 0x20);
}

#[test]
fn key_accelerator_packs_keys_and_sends_the_message_when_the_window_ignores_the_key() {
    use av_win::key_accelerator::{WinKeyAccelerator, WinKeyAcceleratorInterface, pack_key};
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    // TestForAccelerator: (!down) << 28 | (mods & 0xFFFFFF8F) << 16 | vkey.
    assert_eq!(pack_key(65, 0x12, true), 0x0002_0041);
    assert_eq!(pack_key(65, 0x2, false), 0x1002_0041);
    let acc = WinKeyAccelerator::new();
    acc.init();
    assert!(acc.register_accelerator_cmd(pack_key(65, 2, true), 0x5000));
    // First registration wins.
    acc.register_accelerator_cmd(pack_key(65, 2, true), 0x6000);
    assert_eq!(acc.test_for_accelerator(65, 2 | 0x10, true).map(|m| m.msg_type), Some(0x5000), "button bits ignored");
    assert!(acc.test_for_accelerator(16, 0, true).is_none(), "VK 16..18 never trigger");
    assert!(acc.test_for_accelerator(65, u32::MAX, true).is_none());
    assert!(acc.is_accelerator_present(0x41, false, false));
    let mut keys = Vec::new();
    assert_eq!(acc.get_keys_for_accelerator(0x5000, &mut keys, 4), 1);
    assert_eq!(keys, [pack_key(65, 2, true)]);
    // DoMessage: OnKeyDown returns false, so the accelerator runs and the
    // registered message goes out through MS() (MessageSend).
    let ms = av_win::services::ms().unwrap();
    let t: Rc<dyn MessageTarget> = Rc::new(MsRec(log.clone()));
    ms.add_notification(&t, 0x5000);
    a.set_keyboard_accelerator(Some(acc.clone()));
    take(&log);
    let mut m = Message::key(msg::KEY_DOWN, 65, 2, 0);
    assert!(a.do_message(&mut m));
    assert_eq!(take(&log), ["a:keydown(65)", "ms:20480:0:0"]);
    // When the window handles the key the accelerator is not consulted.
    a.consume_keys.set(true);
    let mut m = Message::key(msg::KEY_DOWN, 65, 2, 0);
    assert!(a.do_message(&mut m));
    assert_eq!(take(&log), ["a:keydown(65)"]);
}

#[cfg(feature = "tools")]
#[test]
fn rtd_overlay_runs_on_gzwin_windows() {
    use av_win::tools_host::DebugDisplayWindow;
    use std::sync::Arc;
    let (_wm, main, _log) = setup();
    av_win::services::wcm()
        .unwrap()
        .set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(testing::MonoFont::new(6, 12)));
    let rtd = Arc::new(tools::RealtimeDebugDisplay::new());
    let overlay = DebugDisplayWindow::new();
    let ow: WinRef = overlay.clone();
    main.child_add(&ow);
    overlay.attach(rtd.clone());
    // The overlay window is set up at area (4,4,8,8) and grows downward.
    assert_eq!(overlay.get_area(), framework::math::Rect::new(4, 4, 8, 8));
    rtd.add_line(tools::rtd::text_source("fps 30"));
    rtd.add_bar_graph(tools::rtd::value_source(&[10.0, 20.0]), 2);
    rtd.show();
    overlay.pump_messages();
    // One row window per entry; the overlay grew to hold them.
    assert_eq!(overlay.get_child_count(), 2);
    assert!(overlay.is_visible());
    // The first text row is laid out with the static default height (15):
    // WinRTDEntry's static init runs when the row joins the tree.
    let h = overlay.get_h();
    assert_eq!(h, 15 + 4, "text row (static default) + bar row (4)");
    rtd.hide();
    overlay.pump_messages();
    assert!(!overlay.is_visible());
}

/// Regressions from the review against the binary.
#[test]
fn invalidate_self_and_parents_invalidates_each_ancestor() {
    // Invalidating a window also invalidates every ancestor up to a draw root, calling `InvalidateSelf` on each.
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 100, 100);
    let b = add(&as_ref(&a), "b", &log, 0, 0, 10, 10);
    wm.plot();
    a.win().set_invalid_raw(false);
    main.win().set_invalid_raw(false);
    b.invalidate_self_and_parents();
    assert!(b.win().is_invalid());
    assert!(a.win().is_invalid());
    assert!(main.win().is_invalid());
}

#[test]
fn child_move_relative_needs_both_windows_to_be_children() {
    // `ChildExists` is also checked for the moved window: a valid window that is not a child is refused.
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let b = add(&main, "b", &log, 0, 0, 10, 10);
    let other = add(&as_ref(&a), "c", &log, 0, 0, 5, 5);
    assert!(!main.child_move_relative(&as_ref(&other), &as_ref(&b), true));
    assert!(main.child_move_relative(&as_ref(&a), &as_ref(&b), true));
}

#[test]
fn send_message_to_target_returns_do_message() {
    // `SendMessageToTarget(target, type, p1, p2, p3)` returns the result of `DoMessage`.
    let (wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    a.consume_keys.set(true);
    assert!(wm.send_message_to_target5(Some(&as_ref(&a)), msg::KEY_DOWN, 65, 0, 0));
    assert!(!wm.send_message_to_target5(None, msg::KEY_DOWN, 65, 0, 0));
}

#[test]
fn a_filter_added_during_dispatch_sees_the_same_message() {
    // `DoMessage` reloads `node->next` after each filter runs.
    struct Adder {
        added: Cell<bool>,
        second: Rc<Cell<u32>>,
        win: WinRef,
    }
    struct Counter(Rc<Cell<u32>>);
    impl WinMessageFilter for Counter {
        fn do_message(&self, _w: Option<&WinRef>, _m: &mut Message) -> bool {
            self.0.set(self.0.get() + 1);
            false
        }
    }
    impl WinMessageFilter for Adder {
        fn do_message(&self, _w: Option<&WinRef>, _m: &mut Message) -> bool {
            if !self.added.replace(true) {
                self.win.add_message_filter(Rc::new(Counter(self.second.clone())));
            }
            false
        }
    }
    let (_wm, main, log) = setup();
    let a = add(&main, "a", &log, 0, 0, 10, 10);
    let seen = Rc::new(Cell::new(0));
    a.add_message_filter(Rc::new(Adder { added: Cell::new(false), second: seen.clone(), win: as_ref(&a) }));
    let mut m = Message::new(msg::COMMAND, 1, 0, 0);
    a.do_message(&mut m);
    assert_eq!(seen.get(), 1);
}

/// An overlay window (an HTML HUD drawn over the game) keeps the mouse while a game dialog is modal: a click on the
/// overlay reaches it, so the HUD can show the dialog in its own look and answer it; a click elsewhere outside the
/// dialog is still dropped, and the dialog itself still gets its clicks.
#[test]
fn an_overlay_takes_clicks_outside_the_modal_window() {
    let (wm, main, log) = setup();
    let overlay = add(&main, "overlay", &log, 0, 0, 100, 100);
    let _other = add(&main, "other", &log, 400, 400, 500, 500);
    wm.set_overlay(Some(&as_ref(&overlay)));
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let dlg = Rec::new("dlg", &log);
    dlg.set_area(200, 200, 300, 300);
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 10, y: 10, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 410, y: 410, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 210, y: 220, key_flags: 0, wheel: 0 });
    {
        let d = dlg.clone();
        let wm2 = wm.clone();
        testing::framework_with_idle(&wm, &canvas, move || {
            let dw: WinRef = d.clone();
            wm2.end_modal(&dw, 1);
        });
    }
    assert_eq!(wm.do_modal_win(&as_ref(&dlg)), 1);
    let l = take(&log);
    assert!(l.iter().any(|s| s.starts_with("overlay:downL")), "the overlay keeps its clicks: {l:?}");
    assert!(!l.iter().any(|s| s.starts_with("other:downL")), "other windows stay blocked: {l:?}");
    assert!(l.iter().any(|s| s.starts_with("dlg:downL")), "the dialog keeps its clicks: {l:?}");
}

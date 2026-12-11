//! Tests the custom window: coordinate shifting into the parent, forwarding to the parent and the notification target, and the fill paint.

use std::cell::RefCell;

use framework::math::Rect;
use framework::variant::VariantValue;

use av_win::Message;
use av_win::com;
use av_win::controls::custom::{self, *};
use av_win::message::{key_flags, msg};
use av_win::services;
use av_win::testing;
use av_win::win::{self, WinInterface, WinRef, Window, base};

/// Clears the thread-local services before the thread exits (see the note
/// in tests/tooltip.rs).
struct Teardown;

impl Drop for Teardown {
    fn drop(&mut self) {
        services::clear_all();
    }
}

/// Records (type, p1, p2) of every message, then runs the base window's default message handling.
struct RecWin {
    win: Window,
    log: RefCell<Vec<(u32, u64, u64)>>,
}

impl WinInterface for RecWin {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push((m.msg_type, m.p1, m.p2));
        base::do_message(self, m);
        true
    }
}

#[test]
fn constants_and_factory() {
    let _t = Teardown;
    let _ = testing::setup(64, 64);
    // UIScriptCOMDirector AddCls(1200430703); QI 0x678D1E84.
    assert_eq!(CLSID_GZWIN_CUSTOM, 1200430703);
    assert_eq!(IID_IGZWINCUSTOM, 1737301636);
    assert_eq!(SHIFTED_MESSAGES, 0x2480);
    let w = com::create_window(CLSID_GZWIN_CUSTOM).expect("registered");
    assert!(w.query_interface(IID_IGZWINCUSTOM));
    assert!(w.query_interface(av_win::ids::IID_GZWIN_BASE));
    assert!(custom::as_custom(&*w).is_some_and(|c| c.as_igzwin().is_some()));
    // The ctor does not touch the Window defaults.
    assert_eq!(w.win().flags(), av_win::flags::DEFAULT_FLAGS);
}

#[test]
fn mouse_messages_are_shifted_into_the_parent_and_forwarded() {
    let _t = Teardown;
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let parent = win::finish_new(RecWin { win: Window::new(), log: RefCell::new(Vec::new()) });
    parent.set_area(100, 50, 400, 300);
    let pw: WinRef = parent.clone();
    main.child_add(&pw);
    let c = WinCustom::new();
    c.set_area(10, 20, 110, 80);
    let cw: WinRef = c.clone();
    pw.child_add(&cw);

    // (130, 90) on screen = (20, 20) in the custom window; DoMessage adds
    // GetL/GetT (10, 20) and hands the message to the parent.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 130, 90, key_flags::LBUTTON, 0);
    assert!(wm.process_mouse_message(&mut m), "the parent's DoMessage result");
    let mut m = Message::mouse(msg::MOUSE_MOVE, 131, 91, key_flags::LBUTTON, 0);
    wm.process_mouse_message(&mut m);
    let mut m = Message::mouse(msg::MOUSE_UP_L, 132, 92, 0, 0);
    wm.process_mouse_message(&mut m);
    // The right button is not in the 0x2480 set: forwarded unshifted.
    let mut m = Message::mouse(msg::MOUSE_DOWN_R, 130, 90, key_flags::RBUTTON, 0);
    wm.process_mouse_message(&mut m);
    let mouse: Vec<(u32, u64, u64)> =
        parent.log.borrow().iter().copied().filter(|e| matches!(e.0, 7 | 8 | 10 | 13)).collect();
    assert_eq!(mouse, vec![(7, 30, 40), (13, 31, 41), (10, 32, 42), (8, 20, 20)]);

    // Any other message goes to the parent untouched, without reaching the custom window's own handlers (no base window message handling).
    parent.log.borrow_mut().clear();
    let mut k = Message::key(msg::KEY_DOWN, 65, 0, 1);
    assert!(cw.do_message(&mut k));
    assert_eq!(parent.log.borrow().clone(), vec![(msg::KEY_DOWN, 65, 0)]);
    // The shift is a 64-bit add of the sign-extended origin.
    c.set_area(-5, -7, 10, 10);
    parent.log.borrow_mut().clear();
    let mut m = Message::new(msg::MOUSE_MOVE, 3, 4, 0);
    cw.do_message(&mut m);
    assert_eq!((m.p1, m.p2), (3u64.wrapping_sub(5), 4u64.wrapping_sub(7)));
    // Without a parent: false.
    let lone = WinCustom::new();
    let mut m = Message::new(msg::MOUSE_MOVE, 1, 1, 0);
    assert!(!lone.do_message(&mut m));
}

#[test]
fn key_handlers_forward_to_the_notification_target() {
    let _t = Teardown;
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let target = win::finish_new(RecWin { win: Window::new(), log: RefCell::new(Vec::new()) });
    let tw: WinRef = target.clone();
    main.child_add(&tw);
    let c = WinCustom::new();
    let cw: WinRef = c.clone();
    main.child_add(&cw);
    c.set_notification_target(Some(&tw));
    // {5, key, flags, 0} / {6, key, flags, 0}; the result is the target's.
    assert!(c.on_key_down(65, 3));
    assert!(c.on_key_up(66, 4));
    assert_eq!(target.log.borrow().clone(), vec![(msg::KEY_DOWN, 65, 3), (msg::KEY_UP, 66, 4)]);
    c.set_notification_target(None);
    assert!(!c.on_key_down(65, 0));
}

#[test]
fn paint_fills_with_the_fill_colour() {
    let _t = Teardown;
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let c = WinCustom::new();
    c.set_area(10, 20, 110, 80);
    c.set_fill_color_rgb(0x123456);
    let cw: WinRef = c.clone();
    main.child_add(&cw);
    let soft = gs.screen.soft_context();
    soft.take_log();
    wm.plot();
    let log = soft.take_log();
    let at = log.iter().position(|s| s == "OffsetAbsolute(10,20)").expect("plotted");
    let resume = at + log[at..].iter().position(|s| s == "Resume").unwrap();
    // SetColor(GetFillColorRGB()), Fill(area to draw to).
    assert_eq!(&log[resume + 1..resume + 3], &["SetColor(0x123456)".to_string(), "Fill(0,0,100,60)".to_string()][..]);
    assert_eq!(gs.screen.pixel(10, 20) & 0xFF_FFFF, 0x123456);
    assert_eq!(gs.screen.pixel(109, 79) & 0xFF_FFFF, 0x123456);
    assert_eq!(gs.screen.pixel(110, 80) & 0xFF_FFFF, 0);
}

#[test]
fn interpret_properties_does_nothing() {
    let _t = Teardown;
    let _ = testing::setup(64, 64);
    let c = WinCustom::new();
    c.set_area(1, 2, 3, 4);
    let cw: WinRef = c.clone();
    let before = (cw.get_area(), cw.win().flags(), cw.get_id());
    let params = vec![
        (0x0000_0001u32, Some(VariantValue::Uint32(5))),
        (0x0000_0002, Some(VariantValue::String("(9,9,9,9)".into()))),
    ];
    custom::interpret_properties(&cw, &params, true);
    custom::interpret_properties(&cw, &params, false);
    assert_eq!((cw.get_area(), cw.win().flags(), cw.get_id()), before);
    assert_eq!(before.0, Rect::new(1, 2, 3, 4));
}

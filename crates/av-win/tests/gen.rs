//! Tests for `WinGen` and its title bar: defaults, the window-procedure protocol (which messages reach the procedure, in which order, and what its answers change), the title bar and its system buttons, moving and sizing with the mouse (capture), the close button / ESC / modal end, the `WinGen` flags, colour bars, user data, painting and property interpretation.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::flat_rect::{self, WinFlatRectInterface};
use av_win::controls::r#gen::{
    self as wgen, DummyWinProc, WinGen, WinGenInterface, WinGenTitleBar, WinGenTitleBarInterface, WinProcHitTest,
    WinProcRects, blt_type, gen_flag, msg_type, prop, size_mode, title_flag,
};
use av_win::draw::BufferInterface;
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::rz::CursorManager;
use av_win::script_props::{self, ResKey, ScriptParam, ScriptResources};
use av_win::services;
use av_win::testing::{self, MemBuffer};
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use common::*;
use framework::VariantValue;
use framework::cast::*;
use framework::math::Rect;

// ---------------------------------------------------------------------------
// Test doubles
// ---------------------------------------------------------------------------

fn name(t: u32) -> String {
    match t {
        msg_type::PAINT_BEGIN => "PAINT_BEGIN".into(),
        msg_type::PAINT => "PAINT".into(),
        msg_type::PAINT_END => "PAINT_END".into(),
        msg_type::INIT => "INIT".into(),
        msg_type::SHUTDOWN => "SHUTDOWN".into(),
        msg_type::GET_SIZE_LIMITS => "LIMITS".into(),
        msg_type::LAYOUT => "LAYOUT".into(),
        msg_type::HIT_TEST => "HIT".into(),
        msg_type::ATTACH => "ATTACH".into(),
        msg_type::DETACH => "DETACH".into(),
        msg_type::RELAYOUT => "RELAYOUT".into(),
        t => format!("{t}"),
    }
}

/// A window procedure that logs both entry points and answers per type.
#[derive(Default)]
struct RecProc {
    log: RefCell<Vec<String>>,
    /// `DoWinProcMessage` answers (default false).
    proc_answer: RefCell<HashMap<u32, bool>>,
    /// `DoWinMsg` answers (default false).
    msg_answer: RefCell<HashMap<u32, bool>>,
    /// `GET_SIZE_LIMITS`: written into p1 by `DoWinProcMessage`.
    limits: Cell<Option<Rect>>,
    /// `HIT_TEST`: written into the hit flag.
    hit: Cell<Option<bool>>,
    /// p1 of the last `HIT_TEST`.
    hit_p1: Cell<u64>,
}

impl RecProc {
    fn new() -> Rc<RecProc> {
        Rc::new(RecProc::default())
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
    fn answer_proc(&self, t: u32, v: bool) {
        self.proc_answer.borrow_mut().insert(t, v);
    }
    fn answer_msg(&self, t: u32, v: bool) {
        self.msg_answer.borrow_mut().insert(t, v);
    }
}

impl WinProcInterface for RecProc {
    fn do_win_proc_message(&self, _win: &dyn WinInterface, m: &mut Message) -> bool {
        self.log.borrow_mut().push(format!("P:{}", name(m.msg_type)));
        if m.msg_type == msg_type::GET_SIZE_LIMITS
            && let (Some(l), Some(r)) = (self.limits.get(), WinProcRects::of(m))
        {
            r.p1.set(l);
        }
        if m.msg_type == msg_type::HIT_TEST {
            self.hit_p1.set(m.p1);
            if let (Some(h), Some(r)) = (self.hit.get(), WinProcHitTest::of(m)) {
                r.hit.set(h);
            }
        }
        self.proc_answer.borrow().get(&m.msg_type).copied().unwrap_or(false)
    }
    fn do_win_msg(
        &self,
        _win: &dyn WinInterface,
        t: u32,
        _p1: u64,
        _p2: u64,
        _p3: u64,
        _obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        self.log.borrow_mut().push(format!("M:{}", name(t)));
        self.msg_answer.borrow().get(&t).copied().unwrap_or(false)
    }
}

/// A window procedure that lets Init succeed (like DummyWinProc) and logs.
fn init_ok_proc() -> Rc<RecProc> {
    let p = RecProc::new();
    p.answer_msg(msg_type::INIT, true);
    p
}

struct Env {
    wm: Rc<WindowManager>,
    main: WinRef,
    font: Rc<RecFont>,
}

fn env() -> Env {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let font = RecFont::new(6, 12);
    let f: Rc<dyn av_win::draw::FontInterface> = font.clone();
    services::wcm().unwrap().set_system_font(wgen::FONT_TITLE, Some(f));
    Env { wm, main, font }
}

fn gen_at(e: &Env, l: i32, t: i32, r: i32, b: i32) -> Rc<WinGen> {
    let g = WinGen::new();
    g.set_area(l, t, r, b);
    assert!(e.main.child_add(&as_ref(&g)));
    g
}

// ---------------------------------------------------------------------------
// Constants and defaults
// ---------------------------------------------------------------------------

#[test]
fn constants_and_defaults() {
    let _e = env();
    // The WinGenInterface interface ID is 0x5386_D516.
    assert_eq!(wgen::IID_IGZWINGEN, 0x5386_D516);
    assert_eq!(wgen::CLSID_GZWINGEN, 0x4386_D516);
    // The WinGenTitleBarInterface interface ID is 935880452.
    assert_eq!(wgen::IID_IGZWINGENTITLEBAR, 935880452);
    // IDs of create_title_bar / create_side_bar / the title bar Init.
    assert_eq!(
        [wgen::ID_TITLE_BAR, wgen::ID_SIDE_BAR, wgen::ID_CLOSE, wgen::ID_MINMAX, wgen::ID_GOBACK, wgen::ID_CLOSE_2],
        [1119339345, 1119339346, 1119339347, 1119339348, 1119339349, 1119339350]
    );
    // The window-procedure message types (original: -1564505395 …).
    assert_eq!(msg_type::PAINT_BEGIN.cast_signed(), -1564505395);
    assert_eq!(msg_type::INIT.cast_signed(), -1564505392);
    assert_eq!(msg_type::GET_SIZE_LIMITS.cast_signed(), -1564505390);
    assert_eq!(msg_type::RELAYOUT.cast_signed(), -1564505384);
    // WCM ids (original: -491698808, -491698809, -491698807, -1151652154, 1400356401).
    assert_eq!(wgen::BMP_BACKGROUND, -491698808);
    assert_eq!(wgen::FONT_TITLE, -491698809);
    assert_eq!(wgen::BMP_TITLE_BUTTONS, -491698807);
    assert_eq!(wgen::COLOR_BAR_FILL, -1151652154);
    assert_eq!(wgen::COLOR_BAR_OUTLINE, -1151652153);
    assert_eq!(wgen::TEXT_ELLIPSIS, 1400356401);
    // Constructor defaults: field `f158` = 21, `f178` = 2, and the gutters are 0x404.
    let g = WinGen::new();
    assert_eq!(g.flags_raw(), 21);
    assert_eq!(g.get_background_blit_type(), blt_type::EDGE);
    assert_eq!(g.get_gutters2(), (4, 4));
    assert_eq!(g.get_gutters4(), (4, 4, 4, 4));
    assert_eq!(g.get_user_data(), 0);
    assert!(g.get_win_proc().is_none());
    assert!(g.title_bar().is_none());
    assert_eq!(g.get_clsid(), 1132909846);
    for iid in [wgen::IID_IGZWINGEN, ids::IID_IGZWIN, ids::IID_IGZUNKNOWN, ids::IID_GZWIN_BASE] {
        assert!(g.query_interface(iid));
    }
    assert!(!g.query_interface(ids::IID_IGZWINBTN));
    assert!(wgen::as_win_gen(g.as_win()).is_some());
    // The director's class and the script interpreter.
    let w = av_win::com::create_window(wgen::CLSID_GZWINGEN).expect("CreateNewObject");
    assert!(wgen::as_gen(&*w).is_some());
    assert!(script_props::interpreters().contains(&wgen::IID_IGZWINGEN));
    // The dummy procedure's message check ignores the low bit of the type: `(type & !1) == 0xA2BF8AD0`.
    let d = DummyWinProc;
    let gw: &dyn WinInterface = &*g;
    assert!(d.do_win_msg(gw, msg_type::INIT, 0, 0, 0, None));
    assert!(d.do_win_msg(gw, msg_type::SHUTDOWN, 0, 0, 0, None));
    assert!(!d.do_win_msg(gw, msg_type::LAYOUT, 0, 0, 0, None));
    let mut m = Message::new(msg_type::INIT, 0, 0, 0);
    assert!(!d.do_win_proc_message(gw, &mut m));
    assert!(d.query_interface(1) && d.query_interface(585653646) && !d.query_interface(2));
}

// ---------------------------------------------------------------------------
// The window-procedure protocol
// ---------------------------------------------------------------------------

#[test]
fn set_win_proc_sends_attach_relayout_and_detach() {
    let _e = env();
    let g = WinGen::new();
    let p = RecProc::new();
    assert!(g.set_win_proc(Some(p.clone())));
    // Attaching a procedure sends ATTACH, then RELAYOUT, each first to the procedure and then, unanswered, to the dummy message handler.
    assert_eq!(p.take(), ["P:ATTACH", "M:ATTACH", "P:RELAYOUT", "M:RELAYOUT"]);
    // The same procedure again: nothing.
    assert!(g.set_win_proc(Some(p.clone())));
    assert!(p.take().is_empty());
    // A new one: DETACH to the old, then ATTACH / RELAYOUT to the new.
    let q = RecProc::new();
    q.answer_proc(msg_type::ATTACH, true);
    g.set_win_proc(Some(q.clone()));
    assert_eq!(p.take(), ["P:DETACH", "M:DETACH"]);
    // An answered DoWinProcMessage skips DoWinMsg.
    assert_eq!(q.take(), ["P:ATTACH", "P:RELAYOUT", "M:RELAYOUT"]);
    // SetUserTarget is the virtual SetWinProc.
    assert!(g.set_user_target(None));
    assert_eq!(q.take(), ["P:DETACH", "M:DETACH"]);
    assert!(g.get_win_proc().is_none());
    // GetWinProcAs: the procedure's the interface lookup.
    g.set_win_proc(Some(Rc::new(DummyWinProc)));
    assert!(g.get_win_proc_as(wgen::IID_IGZWINPROC).is_some());
    assert!(g.get_win_proc_as(12345).is_none());
    // controls::set_win_proc is the interface lookup (WinGenInterface) + SetWinProc.
    let gw: WinRef = g.clone();
    let r = RecProc::new();
    assert!(av_win::controls::set_win_proc(&gw, Some(r.clone())));
    assert_eq!(r.take(), ["P:ATTACH", "M:ATTACH", "P:RELAYOUT", "M:RELAYOUT"]);
    let plain: WinRef = av_win::win::new_gzwin();
    assert!(!av_win::controls::set_win_proc(&plain, Some(r.clone())));
}

#[test]
fn init_needs_the_procedure_to_accept_init() {
    let e = env();
    let g = WinGen::new();
    g.set_area(100, 100, 400, 300);
    let p = RecProc::new();
    g.set_win_proc(Some(p.clone()));
    p.take();
    // Neither handler answers INIT, so Init fails and child-add shuts the window down (SHUTDOWN, then clearing the procedure: DETACH) and detaches it.
    // Every message the window receives also goes through the procedure, including SET_FOCUS (17) from Init's focus setting and KILL_FOCUS (16) from Shutdown's hide.
    assert!(!e.main.child_add(&as_ref(&g)));
    assert_eq!(
        p.take(),
        ["P:17", "M:17", "P:INIT", "M:INIT", "P:16", "M:16", "P:SHUTDOWN", "M:SHUTDOWN", "P:DETACH", "M:DETACH"]
    );
    assert!(g.get_win_proc().is_none());
    assert!(g.get_parent_win().is_none());
    // DoWinMsg answering INIT: Init succeeds, then on_layout asks for the
    // size limits and reports the layout.
    let g = WinGen::new();
    g.set_area(100, 100, 400, 300);
    let p = init_ok_proc();
    g.set_win_proc(Some(p.clone()));
    p.take();
    assert!(e.main.child_add(&as_ref(&g)));
    assert_eq!(p.take(), ["P:17", "M:17", "P:INIT", "M:INIT", "P:LIMITS", "M:LIMITS", "P:LAYOUT", "M:LAYOUT"]);
    // Without a procedure Init just lays out (nothing to ask).
    let g2 = gen_at(&e, 0, 0, 300, 200);
    assert!(g2.get_flag(INITIALIZED));
    // DummyWinProc (what the scripts set) lets Init succeed.
    let g3 = WinGen::new();
    g3.set_area(0, 0, 300, 200);
    g3.set_win_proc(Some(Rc::new(DummyWinProc)));
    assert!(e.main.child_add(&as_ref(&g3)));
    // Shutdown: SHUTDOWN, then SetWinProc(nullptr).
    let p = init_ok_proc();
    g2.set_win_proc(Some(p.clone()));
    p.take();
    assert!(g2.shutdown());
    assert_eq!(p.take(), ["P:SHUTDOWN", "M:SHUTDOWN", "P:DETACH", "M:DETACH"]);
    assert!(!g2.get_flag(INITIALIZED) && g2.title_bar().is_none());
}

#[test]
fn do_message_offers_messages_to_the_procedure_first() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    let p = RecProc::new();
    g.set_win_proc(Some(p.clone()));
    p.take();
    // A command the procedure answers never reaches OnCommand (it would
    // post a child delete for the close button).
    p.answer_proc(msg::COMMAND, true);
    let mut m = Message::new(msg::COMMAND, u64::from(wgen::NOTIFY_BUTTON_ACTIVATED), u64::from(wgen::ID_CLOSE), 0);
    assert!(g.do_message(&mut m));
    assert_eq!(p.take(), ["P:3"]);
    assert_eq!(e.wm.posted_count(), 0);
    // Answered by DoWinMsg only: also consumed.
    p.answer_proc(msg::COMMAND, false);
    p.answer_msg(msg::COMMAND, true);
    assert!(g.do_message(&mut m));
    assert_eq!(p.take(), ["P:3", "M:3"]);
    assert_eq!(e.wm.posted_count(), 0);
    // When unanswered, the command goes through the window's default handling, which ends by posting `{1, this}` to its parent via kill_self.
    p.answer_msg(msg::COMMAND, false);
    assert!(g.do_message(&mut m));
    assert_eq!(p.take(), ["P:3", "M:3"]);
    assert_eq!(e.wm.posted_count(), 1);
    e.wm.process_posted_messages();
    assert!(g.get_parent_win().is_none(), "the parent deleted the window");
    // Mouse messages (7..=14) always continue to the default message handling, even when the procedure answers them.
    let g = gen_at(&e, 100, 100, 400, 300);
    let p = RecProc::new();
    g.set_win_proc(Some(p.clone()));
    p.take();
    p.answer_proc(msg::MOUSE_DOWN_L, true);
    let tb = g.title_bar().unwrap();
    let (tx, ty) = (tb.get_l() + 20, tb.get_t() + 2);
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, tx, ty, 0, 0);
    g.do_message(&mut m);
    // (OnMouseDownL's SetCapture sends CAPTURE_CHANGED (18) to the window.)
    assert_eq!(p.take(), ["P:7", "P:18", "M:18"]);
    assert_eq!(g.drag_mode(), size_mode::MOVE, "GZOnMouseDownL ran");
    // RELAYOUT (the message-server notification): only for the window's ID.
    g.set_id(4242);
    let mut m = Message::new(msg_type::RELAYOUT, 4243, 0, 0);
    assert!(!g.do_message(&mut m));
    assert!(p.take().is_empty());
    let mut m = Message::new(msg_type::RELAYOUT, 4242, 0, 0);
    assert!(g.do_message(&mut m));
    assert_eq!(p.take(), ["P:LIMITS", "M:LIMITS", "P:LAYOUT", "M:LAYOUT"]);
    // Init registered the window with MS() for RELAYOUT.
    let ms = services::ms().unwrap();
    let mut m = Message::new(msg_type::RELAYOUT, 4242, 0, 0);
    ms.message_send(&mut m);
    assert_eq!(p.take(), ["P:LIMITS", "M:LIMITS", "P:LAYOUT", "M:LAYOUT"]);
    // Shutdown removes the notification.
    g.shutdown();
    p.take();
    let mut m = Message::new(msg_type::RELAYOUT, 4242, 0, 0);
    ms.message_send(&mut m);
    assert!(p.take().is_empty());
}

#[test]
fn size_limits_clamp_the_user_area_and_resize_the_window() {
    let e = env();
    let g = gen_at(&e, 10, 10, 400, 300);
    let th = g.title_bar().unwrap().get_h();
    let p = init_ok_proc();
    // The procedure answers GET_SIZE_LIMITS with (min w, min h, max w, max h).
    p.limits.set(Some(Rect::new(50, 40, 300, 200)));
    p.answer_proc(msg_type::GET_SIZE_LIMITS, true);
    g.set_win_proc(Some(p.clone()));
    p.take();
    g.set_area(10, 10, 1000, 1000);
    // calc_win_area of the clamped user area: w = 300 + 2 * 4, h = 200 + title
    // + 3 * 4 (top: title + 2 gutters, bottom: 1 gutter).
    assert_eq!(g.get_area(), Rect::new(10, 10, 10 + 308, 10 + 200 + th + 12));
    assert_eq!(p.take(), ["P:LIMITS", "P:LAYOUT", "M:LAYOUT"]);
    let ua = g.get_user_area();
    assert_eq!((ua.right - ua.left, ua.bottom - ua.top), (300, 200));
    // Below the minimum: the window's own minimum size (title bar minimum +
    // 2 gutters) applies first, then the procedure's limits (the height is
    // raised to 40, the width already exceeds 50).
    let (mw, mh) = g.min_size();
    assert_eq!(mw, 128 + 8);
    assert!(mh >= th + 8);
    g.set_area(10, 10, 20, 20);
    let a = g.get_area();
    let ua = g.get_user_area();
    assert_eq!((ua.right - ua.left, ua.bottom - ua.top), (mw - 8, 40), "{a:?}");
}

#[test]
fn hit_test_and_paint_go_through_the_procedure() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    assert!(g.is_point_in_window_screen_coordinates(150, 150));
    let p = init_ok_proc();
    g.set_win_proc(Some(p.clone()));
    p.take();
    // HIT_TEST: p1 = x << 16 | (u16)y in window coordinates; answered with
    // false: the window is not hit.
    p.hit.set(Some(false));
    p.answer_proc(msg_type::HIT_TEST, true);
    assert!(!g.is_point_in_window_screen_coordinates(150, 160));
    assert_eq!(p.hit_p1.get(), (50u64 << 16) | 0x3c);
    assert_eq!(p.take(), ["P:HIT"]);
    // Unanswered: Window's test.
    p.answer_proc(msg_type::HIT_TEST, false);
    assert!(g.is_point_in_window_window_coordinates(50, 60));
    assert_eq!(p.take(), ["P:HIT", "M:HIT"]);
    // Painting: PAINT_BEGIN, the default painting, PAINT, PAINT_END.
    take_dc_log(&*g);
    g.on_paint();
    assert_eq!(p.take(), ["P:PAINT_BEGIN", "M:PAINT_BEGIN", "P:PAINT", "M:PAINT", "P:PAINT_END", "M:PAINT_END"]);
    let l = take_dc_log(&*g);
    let a = g.win.area_to_draw_to();
    // With no bitmap and neither `NO_FILL` nor `NO_OUTLINE` set, draws a raised rectangle: the fill colour is `0xFF000000 - 0x100_0000 + rgb`, then a 3D outline.
    assert_eq!(l[0], format!("SetColor({:#x})", (g.get_fill_color_rgb()).wrapping_sub(0x0100_0000)));
    assert_eq!(l[1], format!("Fill({},{},{},{})", a.left, a.top, a.right, a.bottom));
    assert_eq!(l.len(), 2 + 6, "{l:?}");
    // PAINT_BEGIN answered: no default painting.
    p.answer_proc(msg_type::PAINT_BEGIN, true);
    g.on_paint();
    assert_eq!(p.take(), ["P:PAINT_BEGIN", "P:PAINT", "M:PAINT", "P:PAINT_END", "M:PAINT_END"]);
    assert!(take_dc_log(&*g).is_empty());
    // NO_PAINT: nothing at all.
    g.set_win_gen_flag(gen_flag::NO_PAINT, true);
    g.on_paint();
    assert!(p.take().is_empty());
    assert!(take_dc_log(&*g).is_empty());
}

#[test]
fn default_painting_follows_the_flags_and_the_blit_type() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    let a = g.win.area_to_draw_to();
    let fill = |a: &Rect| format!("Fill({},{},{},{})", a.left, a.top, a.right, a.bottom);
    // NO_OUTLINE without a bitmap: a plain fill.
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
    take_dc_log(&*g);
    g.on_paint();
    assert_eq!(take_dc_log(&*g), [format!("SetColor({:#x})", g.get_fill_color_rgb()), fill(&a)]);
    // NO_OUTLINE | NO_FILL: nothing.
    g.set_win_gen_flag(gen_flag::NO_FILL, true);
    g.on_paint();
    assert!(take_dc_log(&*g).is_empty());
    // NO_FILL only: the white / black outline (two colours, four fills).
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, false);
    g.on_paint();
    let l = take_dc_log(&*g);
    assert_eq!(l.len(), 6);
    assert_eq!(l[0], "SetColor(0xffffffff)");
    assert_eq!(l[3], "SetColor(0xff000000)");
    // A bitmap: TILED → BltTiled(its area → area), STRETCH → Blt, EDGE →
    // DrawBltEdge (PushState first); NO_FILL skips the bitmap.
    g.set_win_gen_flag(gen_flag::NO_FILL, false);
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(30, 30);
    g.set_background_bitmap_typed(blt_type::TILED, Some(bmp.clone()));
    g.on_paint();
    assert_eq!(take_dc_log(&*g), [format!("BltTiled(0,0,30,30 -> {},{},{},{})", a.left, a.top, a.right, a.bottom)]);
    g.set_background_blit_type(blt_type::STRETCH);
    g.on_paint();
    assert_eq!(take_dc_log(&*g), [format!("Blt(0,0,30,30 -> {},{},{},{})", a.left, a.top, a.right, a.bottom)]);
    g.set_background_blit_type(blt_type::EDGE);
    g.on_paint();
    let l = take_dc_log(&*g);
    assert_eq!(l[0], "PushState");
    // The tile is a third of the bitmap.
    assert!(l[2].starts_with("Blt(0,0,10,10 -> "), "{l:?}");
    g.set_win_gen_flag(gen_flag::NO_FILL, true);
    g.on_paint();
    assert!(take_dc_log(&*g).is_empty());
    // Bitmap setters: same pair is a no-op; GetBackgroundBitmap.
    let (t, b) = g.get_background_bitmap_typed();
    assert_eq!(t, blt_type::EDGE);
    assert!(b.is_some() && g.get_background_bitmap().is_some());
    g.set_background_bitmap(None);
    assert!(g.get_background_bitmap().is_none());
}

#[test]
fn init_takes_the_wcm_background_tiled() {
    let e = env();
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(16, 16);
    services::wcm().unwrap().set_system_bmp(wgen::BMP_BACKGROUND, Some(bmp));
    let g = gen_at(&e, 0, 0, 300, 200);
    let (t, b) = g.get_background_bitmap_typed();
    assert_eq!(t, blt_type::TILED);
    assert!(b.is_some());
}

// ---------------------------------------------------------------------------
// The title bar
// ---------------------------------------------------------------------------

#[test]
fn title_bar_with_system_buttons() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    g.set_caption("Window");
    let tb = g.title_bar().expect("title bar");
    // create_title_bar: SetID(0x42B7C351), at the gutters, not sortable,
    // outline flags 15, size mode 5.
    assert_eq!(tb.get_id(), wgen::ID_TITLE_BAR);
    assert_eq!((tb.get_l(), tb.get_t()), (4, 4));
    assert_eq!(tb.get_r(), 300 - 4, "AutoSize to the gutters (mode 5)");
    assert!(!tb.get_flag(SORTABLE));
    assert_eq!(tb.get_outline_flags(), 15);
    assert_eq!(tb.get_size_mode(), 5);
    assert!(flat_rect::as_flat_rect(tb.as_win()).is_some(), "the title bar is a flat rect");
    assert!(wgen::as_title_bar(tb.as_win()).is_some());
    assert_eq!(tb.get_gutters(), (4, 4, 4, 4));
    assert!(tb.get_title_font(wgen::IID_IGZFONT).is_some());
    assert!(tb.get_title_font(7).is_none());
    // The title-bar flags follow the WinGen flags: close visible by default.
    assert_eq!(tb.title_flags(), title_flag::CLOSE_VISIBLE);
    let close = tb.close_button().expect("close button");
    let minmax = tb.minmax_button().expect("min/max button");
    let goback = tb.goback_button().expect("go-back button");
    assert_eq!(close.get_id(), wgen::ID_CLOSE);
    assert_eq!(minmax.get_id(), wgen::ID_MINMAX);
    assert_eq!(goback.get_id(), wgen::ID_GOBACK);
    assert!(close.is_visible() && !minmax.is_visible() && !goback.is_visible());
    assert!(close.is_enabled() && minmax.is_enabled() && goback.is_enabled());
    // The buttons notify the WinGen (the title bar's parent).
    let gw: WinRef = g.clone();
    assert!(Rc::ptr_eq(&close.get_notification_target().unwrap(), &gw));
    // No caption flag on the system buttons.
    assert!(!btn::as_btn(&*close).unwrap().get_btn_flag(btn::btn_flag::CAPTION));
    // place_controls: the close button at the right gutter, vertically
    // centred; the caption limit is its left edge.
    assert_eq!(close.get_r(), tb.get_w() - 4);
    assert_eq!(close.get_t(), (tb.get_h() - close.get_h()) / 2);
    assert_eq!(tb.text_limit(), close.get_l());
    // AutoSize: caption at x 4, vertically centred on the font height.
    assert_eq!(tb.text_pos(), (4, (tb.get_h() - 12) / 2));
    assert_eq!(tb.get_display_caption().as_deref(), Some("Window"));
    // Showing the go-back and min/max buttons (gobackvisible / minmaxvisible)
    // lines them up leftwards: close, go-back, min/max.
    g.set_win_gen_flag(gen_flag::GOBACK_VISIBLE, true);
    g.set_win_gen_flag(gen_flag::MINMAX_VISIBLE, true);
    assert_eq!(tb.title_flags(), title_flag::CLOSE_VISIBLE | title_flag::GOBACK_VISIBLE | title_flag::MINMAX_VISIBLE);
    assert_eq!(goback.get_r(), close.get_l());
    assert_eq!(minmax.get_r(), goback.get_l());
    assert_eq!(tb.text_limit(), minmax.get_l());
    // closedisabled → title flag 0x100: the close button disabled.
    g.set_win_gen_flag(gen_flag::CLOSE_DISABLED, true);
    assert!(!close.is_enabled());
    assert_eq!(tb.title_flags() & title_flag::CLOSE_DISABLED, title_flag::CLOSE_DISABLED);
    // gobackdisabled (0x200) → title flag 0x400, minmaxdisabled (0x400) → 0x200.
    g.set_win_gen_flag(gen_flag::GOBACK_DISABLED, true);
    assert!(!goback.is_enabled() && minmax.is_enabled());
    g.set_win_gen_flag(gen_flag::MINMAX_DISABLED, true);
    assert!(!minmax.is_enabled());
    // The caption is drawn with DrawTextLine after the flat-rect paint.
    e.font.take();
    tb.on_paint();
    let a = tb.win().area_to_draw_to();
    let (tx, ty) = tb.text_pos();
    assert_eq!(
        e.font.draws(),
        [format!("DrawTextLine({},{},\"Window\",0x8000000,0x8000000,false)", tx + a.left, ty + a.top)]
    );
}

#[test]
fn the_display_caption_is_cut_with_an_ellipsis() {
    let e = env();
    let g = gen_at(&e, 100, 100, 300, 300);
    let tb = g.title_bar().unwrap();
    let avail = tb.text_limit() - 4;
    // Fits exactly: kept.
    let fit = "x".repeat((avail / 6).wrap::<usize>());
    g.set_caption(&fit);
    assert_eq!(tb.get_display_caption().unwrap(), fit);
    // Too long: what fits next to "..." (3 * 6 px), trailing blanks
    // trimmed, then the ellipsis.
    let n = ((avail - 18) / 6).wrap::<usize>();
    let mut long = "y".repeat(n - 2);
    long.push_str("  zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz");
    g.set_caption(&long);
    assert_eq!(tb.get_display_caption().unwrap(), format!("{}...", "y".repeat(n - 2)));
    // A WCM text replaces the ellipsis.
    services::wcm().unwrap().set_default_text(wgen::TEXT_ELLIPSIS, Some("~"));
    g.set_caption(&"w".repeat(200));
    let n = ((avail - 6) / 6).wrap::<usize>();
    assert_eq!(tb.get_display_caption().unwrap(), format!("{}~", "w".repeat(n)));
    // One character: always kept.
    g.set_caption("Q");
    assert_eq!(tb.get_display_caption().unwrap(), "Q");
}

#[test]
fn win_gen_flags_create_and_destroy_the_title_bar_and_side_bar() {
    let e = env();
    let g = gen_at(&e, 0, 0, 300, 200);
    let tb = g.title_bar().unwrap();
    let ua = g.get_user_area();
    // calc_user_area: left = h gutter, top = title bottom + v gutter.
    assert_eq!(ua, Rect::new(4, tb.get_b() + 4, 296, 196));
    // The side bar: a colour bar (flat rect) left of the user area.
    g.set_win_gen_flag(gen_flag::SIDE_BAR, true);
    let side = g.get_child_window_from_id(wgen::ID_SIDE_BAR).expect("side bar");
    let fr = flat_rect::as_flat_rect(&*side).unwrap();
    assert_eq!(fr.get_size_mode(), 4);
    assert_eq!(fr.get_outline_flags(), 13);
    assert_eq!(side.get_area(), Rect::new(4, tb.get_b() - 1, 12, 196));
    assert_eq!(g.get_user_area().left, 4 + 4 + 8);
    // create_side_bar sends the side bar, then the title bar, to the back.
    let order: Vec<u32> = g.win.children().iter().map(|c| c.get_id()).collect();
    assert_eq!(&order[order.len() - 2..], [wgen::ID_SIDE_BAR, wgen::ID_TITLE_BAR]);
    // No title bar: removed, the minimum size is twice the gutters, the side
    // bar moves up to the top gutter.
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
    assert!(g.title_bar().is_none());
    assert!(g.get_child_window_from_id(wgen::ID_TITLE_BAR).is_none());
    assert_eq!(g.min_size(), (8, 8));
    assert_eq!(side.get_area(), Rect::new(4, 4, 12, 196));
    assert_eq!(g.get_user_area().top, 4);
    // Back: a new title bar.
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, false);
    assert!(g.title_bar().is_some());
    // Side bar off: deleted.
    g.set_win_gen_flag(gen_flag::SIDE_BAR, false);
    assert!(g.get_child_window_from_id(wgen::ID_SIDE_BAR).is_none());
    assert_eq!(g.get_user_area().left, 4);
}

#[test]
fn color_bars_and_dividers() {
    let e = env();
    let wcm = services::wcm().unwrap();
    wcm.set_default_color_rgb(wgen::COLOR_BAR_FILL, 1, 2, 3);
    wcm.set_default_color_rgb(wgen::COLOR_BAR_OUTLINE, 0x12, 0x34, 0x56);
    let g = gen_at(&e, 0, 0, 300, 200);
    assert!(g.add_color_bar(500, 0, 0, &Rect::new(10, 20, 100, 30)));
    let bar = g.get_child_window_from_id(500).unwrap();
    let fr = flat_rect::as_flat_rect(&*bar).unwrap();
    assert_eq!(bar.get_area(), Rect::new(10, 20, 100, 30));
    assert!(!bar.get_flag(SORTABLE));
    assert_eq!(bar.get_fill_color_rgb(), 0x010203);
    // SetOutlineColor gets the native colour truncated to 16 bits (movzwl).
    assert_eq!(fr.flat_rect().outline_colors_raw(), [0x003456; 4]);
    // A second bar with the same ID: false.
    assert!(!g.add_color_bar(500, 0, 0, &Rect::new(0, 0, 1, 1)));
    // AddDividerH: (h gutter - 1, y, w - h gutter, y + 8), size mode 3,
    // outline 14; its result is AddColorBar's.
    assert!(g.add_divider_h(501, 60));
    let d = g.get_child_window_from_id(501).unwrap();
    assert_eq!(d.get_area(), Rect::new(3, 60, 296, 68));
    let dfr = flat_rect::as_flat_rect(&*d).unwrap();
    assert_eq!((dfr.get_size_mode(), dfr.get_outline_flags()), (3, 14));
    assert!(!g.add_divider_h(501, 70));
    // Dividers follow the width (AutoSize mode 3 on SetArea).
    g.set_area(0, 0, 400, 200);
    assert_eq!(d.get_r(), 396);
    // RemoveColorBar: ChildDelete of the child with the ID.
    assert!(g.remove_color_bar(501));
    assert!(g.get_child_window_from_id(501).is_none());
    assert!(!g.remove_color_bar(501));
}

// ---------------------------------------------------------------------------
// Mouse: moving and sizing
// ---------------------------------------------------------------------------

fn take_log(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn mouse_at(wm: &WindowManager, kind: u32, x: i32, y: i32) {
    let mut m = Message::mouse(kind, x, y, 0, 0);
    wm.process_mouse_message(&mut m);
}

#[test]
fn dragging_the_title_bar_moves_the_window_with_the_capture() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    let tb = g.title_bar().unwrap();
    let gw: WinRef = g.clone();
    let ta = tb.get_area_absolute();
    // A mouse-down on the title bar is passed to the window, which captures the mouse for a MOVE drag.
    mouse_at(&e.wm, msg::MOUSE_DOWN_L, ta.left + 30, ta.top + 3);
    assert_eq!(g.drag_mode(), size_mode::MOVE);
    assert!(Rc::ptr_eq(&e.wm.get_capture().unwrap(), &gw));
    assert_eq!(g.win.mouse_down_offset(), (34, 7));
    // Moves (captured) move the window by the offset from the down point.
    mouse_at(&e.wm, msg::MOUSE_MOVE, ta.left + 50, ta.top + 13);
    assert_eq!(g.get_area(), Rect::new(120, 110, 420, 310));
    mouse_at(&e.wm, msg::MOUSE_MOVE, ta.left + 45, ta.top + 13);
    assert_eq!(g.get_area(), Rect::new(115, 110, 415, 310));
    assert_eq!(tb.get_area_absolute().left, 119, "children follow");
    // A MOVE invalidates all parent windows.
    e.main.win().set_invalid_raw(false);
    mouse_at(&e.wm, msg::MOUSE_MOVE, ta.left + 46, ta.top + 13);
    assert!(e.main.win().is_invalid());
    // Up: the drag ends and the capture is released.
    mouse_at(&e.wm, msg::MOUSE_UP_L, ta.left + 46, ta.top + 13);
    assert_eq!(g.drag_mode(), 0);
    assert!(e.wm.get_capture().is_none());
    // An up without a drag: false.
    assert!(!g.on_mouse_up_l(1, 1, 0));
    // Not MOVEABLE: the title bar does not move the window.
    g.set_win_gen_flag(gen_flag::MOVEABLE, false);
    assert_eq!(wgen::base::calc_size_mode(&*g, 30, 6), size_mode::NONE);
    // MOVEABLE without a title bar: anywhere outside the user area moves.
    g.set_win_gen_flag(gen_flag::MOVEABLE, true);
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
    assert_eq!(wgen::base::calc_size_mode(&*g, 1, 1), size_mode::MOVE);
    let ua = g.get_user_area();
    assert_eq!(wgen::base::calc_size_mode(&*g, ua.left, ua.top), size_mode::NONE, "edges are inside");
    assert_eq!(wgen::base::calc_size_mode(&*g, ua.right, ua.bottom), size_mode::NONE);
}

#[test]
fn sizing_by_the_borders() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    g.set_win_gen_flag(gen_flag::SIZEABLE, true);
    let m = |x, y| wgen::base::calc_size_mode(&*g, x, y);
    // The gutter zones (gutters 4): corners 6/7/8/9, edges 2/3/4/5.
    assert_eq!(m(1, 1), size_mode::TOP_LEFT);
    assert_eq!(m(1, 100), size_mode::LEFT);
    assert_eq!(m(1, 198), size_mode::BOTTOM_LEFT);
    assert_eq!(m(298, 1), size_mode::TOP_RIGHT);
    assert_eq!(m(298, 100), size_mode::RIGHT);
    assert_eq!(m(298, 198), size_mode::BOTTOM_RIGHT);
    assert_eq!(m(150, 1), size_mode::TOP);
    assert_eq!(m(150, 198), size_mode::BOTTOM);
    // The title bar wins over the top zone with MOVEABLE.
    let tb = g.title_bar().unwrap();
    assert_eq!(m(150, tb.get_t() + 1), size_mode::MOVE);
    // Bottom-right drag: right and bottom move, and the down point with them.
    mouse_at(&e.wm, msg::MOUSE_DOWN_L, 100 + 298, 100 + 198);
    assert_eq!(g.drag_mode(), size_mode::BOTTOM_RIGHT);
    mouse_at(&e.wm, msg::MOUSE_MOVE, 100 + 318, 100 + 208);
    assert_eq!(g.get_area(), Rect::new(100, 100, 420, 310));
    assert_eq!(g.win.mouse_down_offset(), (318, 208));
    // The title bar and its buttons follow the width (AutoSize / place_controls).
    assert_eq!(tb.get_r(), 320 - 4);
    let close = tb.close_button().unwrap();
    assert_eq!(close.get_r(), tb.get_w() - 4);
    mouse_at(&e.wm, msg::MOUSE_UP_L, 0, 0);
    // Left drag: only the left edge; the down point stays. The minimum size
    // (title bar) limits the width.
    mouse_at(&e.wm, msg::MOUSE_DOWN_L, 100 + 1, 100 + 100);
    assert_eq!(g.drag_mode(), size_mode::LEFT);
    mouse_at(&e.wm, msg::MOUSE_MOVE, 100 + 11, 100 + 100);
    assert_eq!(g.get_area(), Rect::new(110, 100, 420, 310));
    assert_eq!(g.win.mouse_down_offset(), (1, 100));
    mouse_at(&e.wm, msg::MOUSE_MOVE, 100 + 300, 100 + 100);
    let (mw, _) = g.min_size();
    assert_eq!(g.get_w(), mw, "SetArea clamps to the minimum width");
    mouse_at(&e.wm, msg::MOUSE_UP_L, 0, 0);
}

#[test]
fn hover_cursors_follow_the_zones() {
    let e = env();
    let cm: Rc<CursorManager> = e.wm.get_cursor_manager().unwrap();
    for id in [1, 7, 8, 9, 10, 17] {
        cm.add_cursor(id);
    }
    let g = gen_at(&e, 100, 100, 400, 300);
    let cur = || cm.current_cursor().map(|c| c.id);
    // Only with MOVEABLE | SIZEABLE.
    mouse_at(&e.wm, msg::MOUSE_MOVE, 101, 200);
    assert_eq!(g.hover_mode(), 0);
    g.set_win_gen_flag(gen_flag::SIZEABLE, true);
    mouse_at(&e.wm, msg::MOUSE_MOVE, 101, 200);
    assert_eq!(g.hover_mode(), size_mode::LEFT);
    assert_eq!(cur(), Some(10));
    mouse_at(&e.wm, msg::MOUSE_MOVE, 250, 101);
    assert_eq!(cur(), Some(8));
    mouse_at(&e.wm, msg::MOUSE_MOVE, 101, 101);
    assert_eq!(cur(), Some(9));
    mouse_at(&e.wm, msg::MOUSE_MOVE, 101, 298);
    assert_eq!(cur(), Some(7));
    // A missing cursor falls back to 17.
    cm.remove_cursor(10);
    mouse_at(&e.wm, msg::MOUSE_MOVE, 101, 200);
    assert_eq!(cur(), Some(17));
    // While a size cursor shows, SetCursor only stores the window's cursor.
    let own = cm.add_cursor(55);
    g.set_cursor(Some(own.clone()), true);
    assert_eq!(cur(), Some(17));
    assert_eq!(g.cursor().unwrap().id, 55);
    // Inside the user area: the window's own cursor.
    mouse_at(&e.wm, msg::MOUSE_MOVE, 250, 200);
    assert_eq!(g.hover_mode(), 0);
    assert_eq!(cur(), Some(55));
}

// ---------------------------------------------------------------------------
// Closing: the close button, ESC, the modal end
// ---------------------------------------------------------------------------

#[test]
fn the_close_button_deletes_the_window_through_the_parent() {
    let e = env();
    let g = gen_at(&e, 100, 100, 400, 300);
    let before = e.main.get_child_count();
    let close = g.title_bar().unwrap().close_button().unwrap();
    let a = close.get_area_absolute();
    let (cx, cy) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
    mouse_at(&e.wm, msg::MOUSE_DOWN_L, cx, cy);
    mouse_at(&e.wm, msg::MOUSE_UP_L, cx, cy);
    // The button posted its notifications (hover, pressed, state, activated)
    // to the WinGen ...
    assert!(e.wm.posted_count() > 1);
    e.wm.process_posted_messages();
    // ... whose OnCommand(0x287259F6, ID_CLOSE) posted {1, this} to the
    // parent (the other codes are ignored).
    assert_eq!(e.wm.posted_count(), 1);
    assert!(g.get_parent_win().is_some());
    e.wm.process_posted_messages();
    assert_eq!(e.main.get_child_count(), before - 1);
    assert!(!g.get_flag(INITIALIZED));
    // ID_CLOSE_2 closes too; other IDs and codes do nothing.
    let g = gen_at(&e, 100, 100, 400, 300);
    assert!(!g.on_command(wgen::NOTIFY_BUTTON_ACTIVATED, u64::from(wgen::ID_MINMAX)));
    assert!(!g.on_command(btn::NOTIFY_STATE, u64::from(wgen::ID_CLOSE)));
    assert_eq!(e.wm.posted_count(), 0);
    assert!(g.on_command(wgen::NOTIFY_BUTTON_ACTIVATED, u64::from(wgen::ID_CLOSE_2)));
    e.wm.process_posted_messages();
    assert!(g.get_parent_win().is_none());
}

#[test]
fn keys_escape_and_alt_f4_close_modal_windows_end_the_loop() {
    let e = env();
    let log = log();
    let target = Rec::new("target", &log);
    let g = gen_at(&e, 100, 100, 400, 300);
    g.set_notification_target(Some(&as_ref(&target)));
    // Other keys go to the notification target (SendMsg 5 / 6).
    assert!(g.on_key_down(65, 2));
    assert!(g.on_key_up(65, 2));
    assert_eq!(take_log(&log), ["target:keydown(65,0x2)", "target:keyup(65,0x2)"]);
    // F4 without Alt is just a key.
    g.on_key_down(vk::F4, 0);
    assert_eq!(take_log(&log), ["target:keydown(115,0x0)"]);
    assert_eq!(e.wm.posted_count(), 0);
    // ESC (DEFAULT_KEYS): kill_self(ID_CLOSE): {1, this} posted to the parent.
    assert!(g.on_key_down(vk::ESCAPE, 0));
    assert_eq!(e.wm.posted_count(), 1);
    e.wm.process_posted_messages();
    assert!(g.get_parent_win().is_none());
    // Without DEFAULT_KEYS ESC is forwarded.
    let g = gen_at(&e, 100, 100, 400, 300);
    g.set_notification_target(Some(&as_ref(&target)));
    g.set_win_gen_flag(gen_flag::DEFAULT_KEYS, false);
    g.on_key_down(vk::ESCAPE, 0);
    assert_eq!(take_log(&log), ["target:keydown(27,0x0)"]);
    // Modal: keys are not forwarded, and Alt+F4 ends the modal loop with
    // ID_CLOSE (WinMsgPost(15, this, code) → a canvas private event).
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    g.set_win_gen_flag(gen_flag::DEFAULT_KEYS, true);
    g.set_flag(MODAL, true);
    assert!(!g.on_key_down(65, 0));
    assert!(!g.on_key_up(65, 0));
    assert!(take_log(&log).is_empty());
    assert!(g.on_key_down(vk::F4, key_flags::ALT));
    assert_eq!(
        canvas.pop(),
        Some(CanvasEvent::Private { code: 1792, data1: g.win.handle(), data2: u64::from(wgen::ID_CLOSE) })
    );
    assert_eq!(e.wm.posted_count(), 0);
    g.set_flag(MODAL, false);
}

#[test]
fn a_modal_gen_ends_with_its_close_button() {
    let e = env();
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    let g = WinGen::new();
    g.set_area(100, 100, 400, 300);
    let gw: WinRef = g.clone();
    let step = Rc::new(Cell::new(0));
    {
        let (g, wm, canvas, step) = (g.clone(), e.wm.clone(), canvas.clone(), step.clone());
        testing::framework_with_idle(&wm.clone(), &canvas.clone(), move || {
            step.set(step.get() + 1);
            if step.get() == 1 {
                let close = g.title_bar().unwrap().close_button().unwrap();
                let a = close.get_area_absolute();
                let (cx, cy) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
                for kind in [msg::MOUSE_DOWN_L, msg::MOUSE_UP_L] {
                    canvas.push(CanvasEvent::Mouse { kind, x: cx, y: cy, key_flags: 0, wheel: 0 });
                }
            } else {
                wm.process_posted_messages();
            }
        });
    }
    // DoModalWin: the close button → OnCommand → kill_self (modal) →
    // EndModal(this, ID_CLOSE).
    assert_eq!(e.wm.do_modal_win(&gw), wgen::ID_CLOSE);
}

// ---------------------------------------------------------------------------
// User data, gutters, user area
// ---------------------------------------------------------------------------

struct Unk(u32);

impl framework::Object for Unk {
    // The interface lookup: Object, and the IID the test object was made with (777 or 888).
    framework::interfaces! { Unk {
        dyn framework::Object,
        id 777 => |o| (o.0 == 777).then(|| o.clone() as framework::DynObj),
        id 888 => |o| (o.0 == 888).then(|| o.clone() as framework::DynObj),
    } }
}

#[test]
fn user_data_gutters_and_user_area() {
    let _e = env();
    let g = WinGen::new();
    assert!(g.set_user_data(9));
    assert_eq!(g.get_user_data(), 9);
    // Index 0 only.
    assert!(g.set_user_data_at(0, 11));
    assert_eq!(g.get_user_data_at(0), Some(11));
    assert!(!g.set_user_data_at(1, 12));
    assert_eq!(g.get_user_data_at(1), None);
    assert_eq!(g.get_user_data(), 11);
    // Objects: the interface lookup on the stored object.
    g.set_user_object(5, Some(Rc::new(Unk(777))));
    assert!(g.get_user_object(5, 777).is_some());
    assert!(g.get_user_object(5, 778).is_none());
    assert!(g.get_user_object(6, 777).is_none());
    g.set_user_object(5, Some(Rc::new(Unk(888))));
    assert!(g.get_user_object(5, 777).is_none() && g.get_user_object(5, 888).is_some());
    g.set_user_object(5, None);
    assert!(g.get_user_object(5, 888).is_none());
    g.set_user_object(7, Some(Rc::new(Unk(1))));
    g.remove_user_data(7);
    assert!(g.get_user_object(7, 1).is_none());
    // Gutters: (l, t) only; the four-value getter repeats them.
    assert!(g.set_gutters4(-2, 3, 50, 60));
    assert_eq!(g.get_gutters2(), (254, 3));
    assert_eq!(g.get_gutters4(), (254, 3, 254, 3));
    // User area: stored as is.
    g.set_user_area(&Rect::new(1, 2, 3, 4));
    assert_eq!(g.get_user_area(), Rect::new(1, 2, 3, 4));
}

// ---------------------------------------------------------------------------
// InterpretPropertiesSC3WinGen
// ---------------------------------------------------------------------------

struct Res;

impl ScriptResources for Res {
    fn load_buffer(&self, key: &ResKey) -> Option<Rc<dyn BufferInterface>> {
        (key.group == 0x1234 && key.instance == 0x5678).then(|| MemBuffer::new(8, 8) as Rc<dyn BufferInterface>)
    }
    fn load_string(&self, _key: &ResKey) -> Option<String> {
        None
    }
}

fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.into())))
}

#[test]
fn interpret_properties_sc3wingen() {
    let e = env();
    script_props::set_script_resources(Some(Rc::new(Res)));
    let w = av_win::com::create_window(wgen::CLSID_GZWINGEN).unwrap();
    let g = wgen::as_gen(&*w).unwrap();
    // Pre pass, as the script interpreter hands the properties over.
    let pre = vec![
        u(prop::MOVEABLE, 0),
        u(prop::SIZEABLE, 1),
        u(prop::DEFAULT_KEYS, 0),
        u(prop::CLOSE_VISIBLE, 0),
        u(prop::GOBACK_VISIBLE, 1),
        u(prop::TITLE_BAR, 1),
        u(prop::FILL, 0),
        u(prop::OUTLINE, 1),
        u(prop::PAINT, 1),
        u(prop::USER_DATA, 77),
        s(prop::IMAGE, "{1234,5678}"),
        u(prop::BLT_TYPE, 7),
        s(prop::GUTTERS, "(6,3)"),
    ];
    assert!(script_props::interpret(wgen::IID_IGZWINGEN, &w, &pre, true));
    let f = g.flags_raw();
    assert_eq!(f & gen_flag::MOVEABLE, 0);
    assert_ne!(f & gen_flag::SIZEABLE, 0);
    assert_eq!(f & gen_flag::DEFAULT_KEYS, 0);
    assert_eq!(f & gen_flag::CLOSE_VISIBLE, 0);
    assert_ne!(f & gen_flag::GOBACK_VISIBLE, 0);
    assert_eq!(f & gen_flag::NO_TITLE_BAR, 0, "titlebar 1 → flag 0x1000 cleared");
    assert_ne!(f & gen_flag::NO_FILL, 0, "fill 0 → 0x2000 set");
    assert_eq!(f & (gen_flag::NO_OUTLINE | gen_flag::NO_PAINT), 0);
    assert_eq!(g.get_user_data(), 77);
    // The image: blttype 7 → STRETCH (0 → tiled, 2 → edge, else 1).
    let (t, b) = g.get_background_bitmap_typed();
    assert_eq!(t, blt_type::STRETCH);
    assert_eq!(b.unwrap().width(), 8);
    // SetResourceKeyParam(-1421702051, {0x856DDBAC, 0x1234, 0x5678}) and
    // SetWinImage(0x1234, 0x5678, 0).
    let key = w.get_param(prop::PARAM_IMAGE_KEY).expect("image key param");
    assert_eq!(*key.borrow(), script_props::void_bytes(&[0x856D_DBAC, 0x1234, 0x5678]));
    assert!(w.get_param(script_props::PARAM_GZWIN_IMAGE).is_some());
    assert_eq!(g.get_gutters2(), (6, 3));
    // Finally a DummyWinProc.
    let p = g.get_win_proc().expect("dummy proc");
    assert!(p.query_interface(wgen::IID_IGZWINPROC));
    // It lets Init succeed.
    w.set_area(0, 0, 300, 200);
    assert!(e.main.child_add(&w));
    // Post pass: dividers and blue bars from strings only.
    let post = vec![
        s(prop::DIVIDER, "(900,40)"),
        u(prop::DIVIDER, 5),
        s(prop::BLUE_BAR, "(901,1,2,30,40)"),
        s(prop::BLUE_BAR, "(902,1,2)"),
        s(prop::DIVIDER, "(903)"),
    ];
    assert!(script_props::interpret(wgen::IID_IGZWINGEN, &w, &post, false));
    let d = g.get_child_window_from_id(900).expect("divider");
    assert_eq!((d.get_t(), d.get_b()), (40, 48));
    let bar = g.get_child_window_from_id(901).expect("blue bar");
    assert_eq!(bar.get_area(), Rect::new(1, 2, 30, 40));
    let bfr = flat_rect::as_flat_rect(&*bar).unwrap();
    assert_eq!((bfr.get_size_mode(), bfr.get_outline_flags()), (0, 0));
    assert!(g.get_child_window_from_id(902).is_none());
    assert!(g.get_child_window_from_id(903).is_none());
    // A bad image key: neither the bitmap nor the params.
    let w2 = av_win::com::create_window(wgen::CLSID_GZWINGEN).unwrap();
    script_props::interpret(wgen::IID_IGZWINGEN, &w2, &[s(prop::IMAGE, "{1234}")], true);
    assert!(w2.get_param(prop::PARAM_IMAGE_KEY).is_none());
    // A window that is not a WinGen is left alone.
    let plain: WinRef = av_win::win::new_gzwin();
    script_props::interpret(wgen::IID_IGZWINGEN, &plain, &pre, true);
    assert!(plain.get_param(prop::PARAM_IMAGE_KEY).is_none());
    script_props::set_script_resources(None);
}

#[test]
fn a_derived_class_reaches_the_base_through_the_interface() {
    // A class derived from WinGen (as WinGenTransparent is) that
    // overrides GetWinGenFlag: the base code calls the override.
    struct Derived {
        g: WinGen,
        asked: Cell<u32>,
    }
    impl WinInterface for Derived {
        av_win::impl_win_plumbing!(g.win);
        av_win::win_interface_ids! { Derived { dyn av_win::controls::r#gen::WinGenInterface } }
        fn as_gen_win(
            self: ::std::rc::Rc<Self>,
        ) -> Option<::std::rc::Rc<dyn av_win::controls::r#gen::WinGenInterface>> {
            Some(self)
        }
        fn init(&self) -> bool {
            wgen::base::init(self)
        }
        fn shutdown(&self) -> bool {
            wgen::base::shutdown(self)
        }
    }
    impl WinGenInterface for Derived {
        fn win_gen(&self) -> &WinGen {
            &self.g
        }
        fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
            self
        }
        fn get_win_gen_flag(&self, gen_flag: u32) -> bool {
            self.asked.set(self.asked.get() | gen_flag);
            // No title bar, whatever the flags say.
            gen_flag == gen_flag::NO_TITLE_BAR || wgen::base::get_win_gen_flag(self, gen_flag)
        }
    }
    let e = env();
    let d = av_win::win::finish_new(Derived { g: WinGen::new_data(), asked: Cell::new(0) });
    d.set_area(0, 0, 200, 100);
    assert!(e.main.child_add(&as_ref(&d)));
    assert_ne!(d.asked.get() & gen_flag::NO_TITLE_BAR, 0);
    assert!(d.g.title_bar().is_none());
    assert!(wgen::as_win_gen(d.as_win()).is_some());
    // Init registers the window for RELAYOUT notifications on the message server; the census target is the derived window type.
    let ms = services::ms().unwrap();
    let relayout: Vec<_> = ms
        .census_notifications()
        .unwrap()
        .into_iter()
        .filter(|(t, _)| *t == msg_type::RELAYOUT)
        .flat_map(|(_, v)| v)
        .filter(|t| t.census_type_name().ends_with("Derived"))
        .collect();
    assert_eq!(relayout.len(), 1, "one RELAYOUT notification for the derived window");
    // Title bar standalone: it is a flat rect too.
    let tb = WinGenTitleBar::new();
    assert!(tb.query_interface(flat_rect::IID_IGZWINFLATRECT) && tb.query_interface(wgen::IID_IGZWINGENTITLEBAR));
    assert_eq!(tb.get_min_size(), (128, 8));
    // set_title_bar_flag on a bar without buttons only stores the bits.
    tb.set_title_bar_flag(title_flag::CAPTION_COLOR, true);
    assert_eq!(tb.title_flags(), title_flag::CAPTION_COLOR);
}

/// Adding the notification takes a reference on the window, and shutdown's removal releases it: an initialised window that is removed from its parent and dropped by its owner stays alive and registered until it is shut down.
#[test]
fn the_message_server_keeps_an_initialised_window_alive() {
    let (_wm, main) = review_env();
    let g = av_win::controls::r#gen::WinGen::new();
    let w: WinRef = g.clone();
    assert!(main.child_add(&w));
    assert!(w.get_flag(av_win::flags::INITIALIZED));
    let weak = std::rc::Rc::downgrade(&w);
    assert!(main.child_remove(&w));
    drop(w);
    drop(g);
    let w = weak.upgrade().expect("kept alive by the message server");
    assert!(w.shutdown());
    drop(w);
    assert!(weak.upgrade().is_none(), "released by Shutdown");
}

fn review_env() -> (std::rc::Rc<av_win::mgr::WindowManager>, WinRef) {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use av_win::com;
use av_win::controls::tooltip::{self, *};
use av_win::draw::FontInterface;
use av_win::flags::*;
use av_win::mgr::WindowManager;
use av_win::rz::{self, MessageTarget};
use av_win::services;
use av_win::testing::{self, MemBuffer, MonoFont};
use av_win::{Message, WinRef};

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(0) };
}

fn set_now(t: u32) {
    NOW.with(|n| n.set(t));
}

/// `testing::setup` keeps the services in thread-local storage. If they are still there when the thread exits, the main window's drop calls `services::gs()` on the registry being destroyed and the test aborts. Clear them while the thread is alive.
struct Teardown;

impl Drop for Teardown {
    fn drop(&mut self) {
        rz::set_clock(None);
        services::clear_all();
    }
}

struct Recorder {
    seen: RefCell<Vec<Message>>,
}

impl MessageTarget for Recorder {
    fn do_message(&self, m: &mut Message) -> bool {
        self.seen.borrow_mut().push(m.clone());
        false
    }
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<testing::TestGraphicSystem>,
    mgr: Rc<WinToolTipMgr>,
    font: Rc<MonoFont>,
    rec: Rc<Recorder>,
    _rec_dyn: Rc<dyn MessageTarget>,
    _teardown: Teardown,
}

fn setup() -> Env {
    let (wm, gs) = testing::setup(800, 600);
    set_now(1000);
    rz::set_clock(Some(Rc::new(|| NOW.with(std::cell::Cell::get))));
    let obj = com::get_class_object(CLSID_GZWIN_TOOLTIP_MGR, IID_IGZWINTOOLTIPMGR).expect("factory");
    let mgr = tooltip::as_tooltip_mgr(&obj).expect("tooltip manager");
    let font = MonoFont::new(6, 12);
    let f: Rc<dyn FontInterface> = font.clone();
    assert!(WinToolTipMgrInterface::init(&*mgr, Some(f), 2, 1));
    let rec = Rc::new(Recorder { seen: RefCell::new(Vec::new()) });
    let rec_dyn: Rc<dyn MessageTarget> = rec.clone();
    let ms = services::ms().unwrap();
    ms.add_notification(&rec_dyn, MSG_TIP_SHOWN);
    ms.add_notification(&rec_dyn, MSG_TIP_TIMED_OUT);
    Env { wm, gs, mgr, font, rec, _rec_dyn: rec_dyn, _teardown: Teardown }
}

fn tip_win(env: &Env) -> WinRef {
    env.wm.get_main_window().unwrap().get_child_window_from_id(TIP_WINDOW_ID).expect("tip window")
}

fn info(text: &str, flags: u32, rect: Rect) -> Rc<RefCell<TooltipInfo>> {
    Rc::new(RefCell::new(TooltipInfo {
        version: 1,
        flags,
        text: Some(text.to_string()),
        rect,
        text_color: 0x000000,
        background_color: 0xFFFFE0,
        border_color: 0x102030,
        tip_id: 0,
    }))
}

fn send(m: &mut Message) {
    services::ms().unwrap().message_send(m);
}

/// One frame: the manager's tick (timers, then posted window messages) and
/// the message server's tick (posted MS messages).
fn frame(env: &Env) {
    env.wm.on_tick(0);
    services::ms().unwrap().on_tick();
}

#[test]
fn constants_match_the_binary() {
    // WinCOMDirector ctor AddCls(583012558, …); QI 0x22C010CD / 0x22C010CF.
    assert_eq!(CLSID_GZWIN_TOOLTIP_MGR, 583012558);
    assert_eq!(IID_IGZWINTOOLTIPMGR, 583012557);
    assert_eq!(IID_IGZWINTOOLTIP, 583012559);
    // Init SetID(0x82F0121D) = -2098195939.
    assert_eq!(TIP_WINDOW_ID.cast_signed(), -2098195939);
    // Init AddNotification list (0x533CCA1E, 0x22C010D0..D2, D5, D6, D8).
    assert_eq!(MSG_TIMER_TICK, 1396492830);
    assert_eq!(REGISTERED_MESSAGES, [1396492830, 583012560, 583012561, 583012562, 583012565, 583012566, 583012568]);
    assert_eq!((MSG_TIP_SHOWN, MSG_TIP_TIMED_OUT), (583012563, 583012564));
    // The tooltip handles a message only when its type plus `0x1D3837C8` falls in the range 0..4.
    assert_eq!(TIPWIN_SHOW.cast_signed(), -490223560);
    assert_eq!(TIPWIN_HIDE.cast_signed(), -490223559);
    assert_eq!(TIPWIN_TEXT_COLOR.cast_signed(), -490223558);
    assert_eq!(TIPWIN_BACKGROUND_COLOR.cast_signed(), -490223557);
    assert_eq!(TIPWIN_BORDER_COLOR.cast_signed(), -490223556);
    assert_eq!(HIDE_ALL_ID.cast_signed(), -559038737);
    // Init SetPeriod/SetResolution(0x2EE); the tip-start value is set to 0x300000001.
    assert_eq!(TIMER_PERIOD_MS, 750);
    assert_eq!((SHOW_DELAY_TICKS, HIDE_DELAY_TICKS), (1, 3));
    // CopyTipInfo DefaultText(0x5377BE31).
    assert_eq!(TEXT_ID_ELLIPSIS, 1400356401);
}

#[test]
fn create_new_object_defaults_and_query_interface() {
    let _t = Teardown;
    let _ = testing::setup(64, 64);
    let m = WinToolTipMgr::create_new_object();
    // Creating a new object sets most fields to 0 and one field to -1.
    assert!(!m.is_inited());
    assert_eq!((m.show_ticks(), m.hide_ticks(), m.ticks(), m.is_shown()), (0, 0, 0, false));
    assert_eq!(m.last_tip_id(), 0);
    assert_eq!(m.current_tip_id(), 0xFFFF_FFFF);
    // CallbackTimer ctor defaults until Init.
    assert_eq!((m.timer().get_period(), m.timer().get_resolution()), (1000, 100));
    assert!(<WinToolTipMgr as framework::Object>::interface_ids().contains(&583012557));
    assert!(<WinToolTipMgr as framework::Object>::interface_ids().contains(&1));
    assert!(!<WinToolTipMgr as framework::Object>::interface_ids().contains(&583012559));
}

#[test]
fn init_creates_the_tip_window() {
    let env = setup();
    assert!(env.mgr.is_inited());
    assert_eq!((env.mgr.timer().get_period(), env.mgr.timer().get_resolution()), (750, 750));
    let w = tip_win(&env);
    // SetID, HideWindow, draw root, the 256x64 buffer, the font and margins.
    assert!(!w.is_visible());
    assert!(w.get_flag(DRAW_ROOT));
    assert!(w.get_flag(INITIALIZED));
    assert!(w.query_interface(IID_IGZWINTOOLTIP));
    assert!(w.query_interface(av_win::ids::IID_GZWIN_BASE));
    let t = tooltip::as_tooltip(&*w).unwrap();
    let b = t.buffer().unwrap();
    assert_eq!((b.width(), b.height()), (256, 64));
    assert_eq!(t.margins(), (2, 1));
    let f: Rc<dyn FontInterface> = env.font.clone();
    assert!(Rc::ptr_eq(&t.font().unwrap(), &f));
    // Never hit by the mouse.
    assert!(!w.is_point_in_window_screen_coordinates(0, 0));
    assert!(!w.is_point_in_window_window_coordinates(0, 0));
    assert!(!w.is_point_in_window_parent_coordinates(0, 0));
    // Init twice: nothing new.
    let f: Rc<dyn FontInterface> = env.font.clone();
    assert!(WinToolTipMgrInterface::init(&*env.mgr, Some(f), 0, 0));
    assert_eq!(env.wm.get_main_window().unwrap().get_child_count(), 1);
    // Shutdown unregisters and deletes the window.
    assert!(WinToolTipMgrInterface::shutdown(&*env.mgr));
    assert!(env.wm.get_main_window().unwrap().get_child_window_from_id(TIP_WINDOW_ID).is_none());
    let mut m = Message::new(MSG_TIP_HIDE_ALL, 7, 0, 0);
    send(&mut m);
    assert_eq!(m.p1, 7, "no longer registered");
}

#[test]
fn tip_shows_after_one_tick_and_hides_after_three() {
    let env = setup();
    let i = info("Hello", 0, Rect::new(100, 100, 150, 120));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    // on_tip_start: hide_tip(f5c) first (posts HIDE), ID 1 written back.
    assert_eq!(i.borrow().tip_id, 1);
    assert_eq!(env.mgr.current_tip_id(), 1);
    assert_eq!((env.mgr.ticks(), env.mgr.show_ticks(), env.mgr.hide_ticks()), (0, 1, 3));
    assert!(env.mgr.timer().is_running());
    assert_eq!(env.wm.posted_count(), 1);
    let w = tip_win(&env);
    assert_eq!(w.get_caption(), "Hello");

    frame(&env);
    assert!(!w.is_visible());
    set_now(1749);
    frame(&env);
    assert!(!env.mgr.is_shown());

    // 750 ms: the timer posts the tick; the MS tick delivers it.
    set_now(1750);
    env.wm.on_tick(0);
    assert_eq!(services::ms().unwrap().pending(), 1);
    services::ms().unwrap().on_tick();
    assert!(env.mgr.is_shown());
    assert_eq!(env.wm.posted_count(), 1, "SHOW posted to the tip window");
    frame(&env);
    assert!(w.is_visible());
    // "Hello": 5 * 6 = 30 wide, 12 high, + 2 * (2, 1) margins = 34 x 14,
    // centred below the anchor: x = (150 - (100 + 34)) / 2 + 100 = 108,
    // y = 120 + 2 = 122.
    assert_eq!(w.get_area(), Rect::new(108, 122, 142, 136));
    let seen: Vec<(u32, u64)> = env.rec.seen.borrow().iter().map(|m| (m.msg_type, m.p1)).collect();
    assert_eq!(seen, vec![(MSG_TIP_SHOWN, 1)]);

    set_now(2500);
    frame(&env);
    assert_eq!(env.mgr.ticks(), 2);
    assert!(w.is_visible());

    // Third tick: hide_tip(1), then {583012564, f5c} read after the reset.
    set_now(3250);
    frame(&env);
    assert_eq!(env.mgr.ticks(), 3);
    assert!(!env.mgr.is_shown());
    assert!(!env.mgr.timer().is_running());
    assert_eq!(env.mgr.current_tip_id(), 0xFFFF_FFFF);
    frame(&env);
    assert!(!w.is_visible());
    let seen: Vec<(u32, u64)> = env.rec.seen.borrow().iter().map(|m| (m.msg_type, m.p1)).collect();
    assert_eq!(seen, vec![(MSG_TIP_SHOWN, 1), (MSG_TIP_TIMED_OUT, 0xFFFF_FFFF)]);
}

#[test]
fn show_now_and_no_timer_flags() {
    let env = setup();
    let i = info("Now", TIP_SHOW_NOW | TIP_NO_TIMER, Rect::new(10, 10, 20, 20));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    assert!(env.mgr.is_shown());
    assert!(!env.mgr.timer().is_running());
    // HIDE (from hide_tip) then SHOW.
    assert_eq!(env.wm.posted_count(), 2);
    frame(&env);
    let w = tip_win(&env);
    assert!(w.is_visible());
    set_now(100_000);
    frame(&env);
    frame(&env);
    assert!(w.is_visible(), "no timer, no timeout");
    // A hide for another ID is ignored; for this one it hides.
    send(&mut Message::new(MSG_TIP_HIDE, 99, 0, 0));
    assert_eq!(env.wm.posted_count(), 0);
    send(&mut Message::new(MSG_TIP_HIDE, 1, 0, 0));
    frame(&env);
    assert!(!w.is_visible());

    // TIP_NO_TIMER alone shows at once too (on_tip_start's second branch).
    let j = info("Later", TIP_NO_TIMER, Rect::new(10, 10, 20, 20));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &j));
    assert_eq!(j.borrow().tip_id, 2);
    assert!(env.mgr.is_shown());
    frame(&env);
    assert!(w.is_visible());
    // A start message without the info pointer does nothing.
    send(&mut Message::new(MSG_TIP_START, 0, 0, 0));
    assert_eq!(env.mgr.current_tip_id(), 2);
}

#[test]
fn hide_all_writes_deadbeef_into_the_message() {
    let env = setup();
    let i = info("X", TIP_SHOW_NOW, Rect::new(0, 0, 10, 10));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    frame(&env);
    let mut m = Message::new(MSG_TIP_HIDE_ALL, 1234, 0, 0);
    send(&mut m);
    // DoMessage case 583012568: p1 = 0x00000000DEADBEEF, hide_tip(0xDEADBEEF).
    assert_eq!(m.p1, 0xDEAD_BEEF);
    assert_eq!(env.mgr.current_tip_id(), 0xFFFF_FFFF);
    frame(&env);
    assert!(!tip_win(&env).is_visible());
}

#[test]
fn update_requires_a_shown_tip() {
    let env = setup();
    let i = info("One", 0, Rect::new(100, 100, 150, 120));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    frame(&env);
    let j = info("Two", 0, Rect::new(300, 300, 350, 320));
    j.borrow_mut().tip_id = 1;
    // Not shown yet: ignored.
    send(&mut tooltip::tip_info_message(MSG_TIP_UPDATE, &j));
    assert_eq!(tip_win(&env).get_caption(), "One");
    set_now(1750);
    frame(&env);
    frame(&env);
    send(&mut tooltip::tip_info_message(MSG_TIP_UPDATE, &j));
    assert_eq!(tip_win(&env).get_caption(), "Two");
    frame(&env);
    // "Two" 18 + 4 wide: x = (350 - (300 + 22)) / 2 + 300 = 314, y = 322.
    assert_eq!(tip_win(&env).get_area(), Rect::new(314, 322, 336, 336));
}

#[test]
fn colour_messages_forward_the_tip_id_as_the_colour() {
    let env = setup();
    let i = info("C", TIP_SHOW_NOW | TIP_NO_TIMER, Rect::new(0, 0, 10, 10));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    frame(&env);
    let w = tip_win(&env);
    let t = tooltip::as_tooltip(&*w).unwrap();
    // CopyTipInfo translated the info colours (native = packed RGB here).
    assert_eq!(t.colors(), (0x000000, 0xFFFFE0, 0x102030));
    // A colour message for another tip is ignored.
    send(&mut Message::new(MSG_TIP_TEXT_COLOR, 5, 0x00FF00, 0));
    assert_eq!(env.wm.posted_count(), 0);
    // For the current one, {TIPWIN_TEXT_COLOR, p1} is posted: the ID (1)
    // becomes the colour.
    send(&mut Message::new(MSG_TIP_TEXT_COLOR, 1, 0x00FF00, 0));
    send(&mut Message::new(MSG_TIP_BACKGROUND_COLOR, 1, 0x00FF00, 0));
    frame(&env);
    assert_eq!(t.colors(), (0x000001, 0x000001, 0x102030));
    // The border colour message exists only on the window side.
    let mut m = Message::new(TIPWIN_BORDER_COLOR, 0xABCDEF, 0, 0);
    assert!(w.do_message(&mut m));
    assert_eq!(t.colors().2, 0xABCDEF);
    // Other messages are not handled at all.
    let mut m = Message::mouse(av_win::msg::MOUSE_DOWN_L, 1, 1, 0, 0);
    assert!(!w.do_message(&mut m));
}

#[test]
fn copy_tip_info_cuts_long_text_and_defaults_the_placement() {
    let env = setup();
    let w = tip_win(&env);
    let t = tooltip::as_tooltip(&*w).unwrap();
    let long = "abcdefghij".repeat(5);
    let mut i = TooltipInfo { text: Some(long.clone()), rect: Rect::new(1, 2, 3, 4), ..Default::default() };
    assert!(t.copy_tip_info(&i));
    // 50 chars * 6 px > 256: CalculateCharsToFitInWidth(256) = 42 != 50, the
    // ellipsis "..." is 18 px, (256 - 18) / 6 = 39 chars fit, erase(38),
    // RTrim, append.
    assert_eq!(w.get_caption(), format!("{}...", &long[..38]));
    assert_eq!(t.anchor(), Rect::new(1, 2, 3, 4));
    // Flags below 0x1_0000 get 0x8000000.
    assert_eq!(t.placement(), TIP_PLACE_BELOW_CENTER);
    i.flags = TIP_PLACE_LEFT_TOP | TIP_NO_TIMER;
    t.copy_tip_info(&i);
    assert_eq!(t.placement(), TIP_PLACE_LEFT_TOP | TIP_NO_TIMER);
    // Trailing blanks before the cut are trimmed.
    let spaced = format!("{}{}", "a".repeat(36), "   bbbbbbbbbbbbbbbbbbbb");
    i.text = Some(spaced.clone());
    t.copy_tip_info(&i);
    assert_eq!(w.get_caption(), format!("{}...", "a".repeat(36)));
    // The control manager's ellipsis text replaces "...".
    services::wcm().unwrap().set_default_text(TEXT_ID_ELLIPSIS, Some("~"));
    i.text = Some(long.clone());
    t.copy_tip_info(&i);
    assert_eq!(w.get_caption(), format!("{}~", &long[..40]));
    // A text that fits stays; a null text clears.
    i.text = Some("short".into());
    t.copy_tip_info(&i);
    assert_eq!(w.get_caption(), "short");
    i.text = None;
    t.copy_tip_info(&i);
    assert_eq!(w.get_caption(), "");
    assert!(!t.update_offscreen_buffer(), "no text, no update");
}

#[test]
fn placement_switch() {
    // update_offscreen_buffer: the bits are tested from 0x1_0000 up.
    let r = Rect::new(100, 100, 150, 120);
    let (w, h) = (20, 10);
    assert_eq!(tooltip::place_tip(TIP_PLACE_TOP_LEFT_INSIDE | TIP_PLACE_LEFT_TOP, &r, w, h), (100, 100));
    assert_eq!(tooltip::place_tip(TIP_PLACE_LEFT_TOP, &r, w, h), (78, 100));
    assert_eq!(tooltip::place_tip(TIP_PLACE_LEFT_CENTER, &r, w, h), (78, 105));
    assert_eq!(tooltip::place_tip(TIP_PLACE_LEFT_BOTTOM, &r, w, h), (78, 110));
    assert_eq!(tooltip::place_tip(TIP_PLACE_RIGHT_TOP, &r, w, h), (152, 100));
    assert_eq!(tooltip::place_tip(TIP_PLACE_RIGHT_CENTER, &r, w, h), (152, 105));
    assert_eq!(tooltip::place_tip(TIP_PLACE_RIGHT_BOTTOM, &r, w, h), (152, 110));
    assert_eq!(tooltip::place_tip(TIP_PLACE_ABOVE_LEFT, &r, w, h), (100, 88));
    assert_eq!(tooltip::place_tip(TIP_PLACE_ABOVE_CENTER, &r, w, h), (115, 88));
    assert_eq!(tooltip::place_tip(TIP_PLACE_ABOVE_RIGHT, &r, w, h), (130, 88));
    assert_eq!(tooltip::place_tip(TIP_PLACE_BELOW_LEFT, &r, w, h), (100, 122));
    assert_eq!(tooltip::place_tip(TIP_PLACE_BELOW_CENTER, &r, w, h), (115, 122));
    assert_eq!(tooltip::place_tip(TIP_PLACE_BELOW_RIGHT, &r, w, h), (130, 122));
    // When both placement flags are set, the one with the lower bit value takes precedence. With no placement flag set, the tip is centred below.
    assert_eq!(tooltip::place_tip(TIP_PLACE_BELOW_CENTER | TIP_PLACE_BELOW_RIGHT, &r, w, h), (115, 122));
    assert_eq!(tooltip::place_tip(0, &r, w, h), (115, 122));
    // C division rounds toward zero: (100 - (101 + 20)) / 2 = -10.
    assert_eq!(tooltip::place_tip(TIP_PLACE_ABOVE_CENTER, &Rect::new(101, 0, 100, 0), w, h).0, 91);
}

#[test]
fn offscreen_buffer_contents_lines_and_clamping() {
    let env = setup();
    let w = tip_win(&env);
    let t = tooltip::as_tooltip(&*w).unwrap();
    let i = TooltipInfo {
        text: Some("Hello".into()),
        rect: Rect::new(100, 100, 150, 120),
        text_color: 0x010203,
        background_color: 0xFFFFE0,
        border_color: 0x102030,
        ..Default::default()
    };
    t.copy_tip_info(&i);
    env.font.drawn.borrow_mut().clear();
    assert!(t.update_offscreen_buffer());
    assert_eq!(t.text_rect(), Rect::new(0, 0, 34, 14));
    // DrawTextParagraph inside the margins.
    assert_eq!(env.font.drawn.borrow().clone(), vec![(2, 1, "Hello".to_string())]);
    let mb = t.buffer().unwrap();
    // DrawRectangleOutline: top, bottom (b - 1), right (r - 1), left.
    for (x, y) in [(0, 0), (33, 0), (0, 13), (33, 13), (17, 0), (17, 13), (0, 7), (33, 7)] {
        assert_eq!(mb.get_pixel(x, y), 0x102030, "border at {x},{y}");
    }
    assert_eq!(mb.get_pixel(1, 1), 0xFFFFE0);
    assert_eq!(mb.get_pixel(34, 0), 0, "outside the text rect");

    // Two lines: width of the widest, heights summed.
    t.copy_tip_info(&TooltipInfo { text: Some("ab\ncdef".into()), ..i.clone() });
    t.update_offscreen_buffer();
    assert_eq!(t.text_rect(), Rect::new(0, 0, 28, 26));
    // An empty line in the middle is not measured (SplitToken quirk).
    t.copy_tip_info(&TooltipInfo { text: Some("a\n\nb".into()), ..i.clone() });
    t.update_offscreen_buffer();
    assert_eq!(t.text_rect(), Rect::new(0, 0, 10, 26));
    // Taller than the buffer: clamped to 64.
    t.copy_tip_info(&TooltipInfo { text: Some("1\n2\n3\n4\n5\n6".into()), ..i.clone() });
    t.update_offscreen_buffer();
    assert_eq!(t.text_rect().bottom, 64);

    // Clamped into the main window (2 pixel margin).
    t.copy_tip_info(&TooltipInfo { text: Some("Hello".into()), rect: Rect::new(790, 590, 800, 600), ..i.clone() });
    t.update_offscreen_buffer();
    assert_eq!(w.get_area(), Rect::new(800 - 2 - 34, 600 - 2 - 14, 798, 598));
    t.copy_tip_info(&TooltipInfo {
        text: Some("Hello".into()),
        rect: Rect::new(0, 0, 0, 0),
        flags: TIP_PLACE_ABOVE_LEFT,
        ..i.clone()
    });
    t.update_offscreen_buffer();
    assert_eq!((w.get_l(), w.get_t()), (2, 2));
}

#[test]
fn set_font_compares_the_first_margin_twice() {
    let env = setup();
    let w = tip_win(&env);
    let t = tooltip::as_tooltip(&*w).unwrap();
    let f: Rc<dyn FontInterface> = env.font.clone();
    // Margins are (2, 1) now; a call with (2, 2) passes the margin check and the font is the same,
    // so nothing changes (the flag keeps 1).
    t.set_font(Some(f.clone()), 2, 2);
    assert_eq!(t.margins(), (2, 1));
    t.set_font(Some(f.clone()), 3, 4);
    assert_eq!(t.margins(), (3, 4));
    t.set_font(None, 3, 3);
    assert!(t.font().is_none());
    assert_eq!(t.margins(), (3, 4));
}

#[test]
fn paint_blits_the_buffer_through_the_draw_root_strategy() {
    let env = setup();
    let i = info("Hello", TIP_SHOW_NOW | TIP_NO_TIMER, Rect::new(100, 100, 150, 120));
    send(&mut tooltip::tip_info_message(MSG_TIP_START, &i));
    frame(&env);
    let soft = env.gs.screen.soft_context();
    soft.take_log();
    env.wm.plot();
    let log = soft.take_log();
    // PlotComposite of the draw-root tip window, Paint's Blt of the text
    // rect to the area to draw to (relative to the draw area origin).
    let expected = [
        "PushTransform",
        "OffsetAbsolute(108,122)",
        "ClipAbsolute(108,122,142,136)",
        "ClipReset",
        "GetTransformStackDepth",
        "PushState",
        "ResetToDefaultState",
        "SetAlphaBlend(0)",
        "SetBltModulate(false)",
        "SetColor(0xffffffff)",
        "Resume",
        "Blt(0,0,34,14 -> 0,0,34,14)",
        "Suspend",
        "PopState",
        "PopTransform",
    ];
    let start = log.iter().position(|s| s == "OffsetAbsolute(108,122)").expect("tip plotted") - 1;
    assert_eq!(&log[start..start + expected.len()], &expected[..]);
    // The blit copied the rendered tip onto the screen.
    assert_eq!(env.gs.screen.pixel(108, 122) & 0xFF_FFFF, 0x102030);
    assert_eq!(env.gs.screen.pixel(109, 123) & 0xFF_FFFF, 0xFFFFE0);
}

#[test]
fn draw_rectangle_outline_and_split_token_helpers() {
    let _t = Teardown;
    let _ = testing::setup(16, 16);
    let b = MemBuffer::new(8, 8);
    assert!(tooltip::draw_rectangle_outline(&*b, &Rect::new(1, 1, 5, 4), 0xFF0000, 1));
    for (x, y) in [(1, 1), (4, 1), (1, 3), (4, 3), (1, 2), (4, 2)] {
        assert_eq!(b.pixel(x, y) & 0xFF_FFFF, 0xFF0000);
    }
    assert_eq!(b.pixel(2, 2) & 0xFF_FFFF, 0);
    let mut s = b"ab\ncd".to_vec();
    assert_eq!(tooltip::split_token(&mut s, b"\n"), b"ab".to_vec());
    assert_eq!(s, b"cd".to_vec());
    assert_eq!(tooltip::split_token(&mut s, b"\n"), Vec::<u8>::new());
    assert_eq!(s, b"cd".to_vec(), "no delimiter: empty token, string kept");
    let mut t = b"x \t".to_vec();
    tooltip::rtrim(&mut t);
    assert_eq!(t, b"x".to_vec());
}

//! Tests for the pie menu's layout and item placement math, with expected values worked out by hand from the formulas, paint call sequences, and notifications delivered while a popup runs in the window manager's modal loop.

use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::rc::Rc;

use framework::math::Rect;

use av_win::Message;
use av_win::com;
use av_win::controls::pie_menu::{self, *};
use av_win::draw::{BufferInterface, FontInterface};
use av_win::message::{key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::services;
use av_win::testing::{self, MemBuffer, MonoFont};
use av_win::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Clears the thread-local services before the thread exits (see the note
/// in tests/tooltip.rs).
struct Teardown;

impl Drop for Teardown {
    fn drop(&mut self) {
        services::clear_all();
    }
}

/// The notification target: records OnCommand(code, param).
struct CmdWin {
    win: Window,
    cmds: RefCell<Vec<(u32, u64)>>,
}

impl WinInterface for CmdWin {
    av_win::impl_win_plumbing!(win);

    fn on_command(&self, code: u32, param_value: u64) -> bool {
        self.cmds.borrow_mut().push((code, param_value));
        true
    }
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<testing::TestGraphicSystem>,
    parent: Rc<CmdWin>,
    pie: Rc<WinPieMenu>,
    pie_win: WinRef,
    font: Rc<MonoFont>,
    _teardown: Teardown,
}

impl Env {
    fn h(&self) -> u64 {
        self.pie_win.win().handle()
    }
    fn cmds(&self) -> Vec<(u32, u64)> {
        self.parent.cmds.borrow().clone()
    }
    fn codes(&self) -> Vec<u32> {
        self.parent.cmds.borrow().iter().map(|c| c.0).collect()
    }
}

/// A pie menu (from its class factory) under an 800x600 notification
/// target, the 6x12 test font as `WCM()`'s system font 0x68963C4C, title
/// "T" and the given items.
fn setup(items: &[&str]) -> Env {
    let (wm, gs) = testing::setup(800, 600);
    let font = MonoFont::new(6, 12);
    let f: Rc<dyn FontInterface> = font.clone();
    services::wcm().unwrap().set_system_font(SYSTEM_FONT_PIE, Some(f));
    let main = wm.get_main_window().unwrap();
    let parent = win::finish_new(CmdWin { win: Window::new(), cmds: RefCell::new(Vec::new()) });
    parent.set_area(0, 0, 800, 600);
    let pw: WinRef = parent.clone();
    assert!(main.child_add(&pw));
    let pie_win = com::create_window(CLSID_GZWIN_PIE_MENU).expect("factory");
    let pie = pie_menu::pie_menu_rc(&pie_win).unwrap();
    assert!(parent.child_add(&pie_win));
    pie.set_title("T");
    for it in items {
        pie.insert_string(it, None);
    }
    Env { wm, gs, parent, pie, pie_win, font, _teardown: Teardown }
}

/// The angle Layout gives direction `d`: (2 - d) * PI/4, plus 2PI while
/// negative.
fn dir_angle(d: i32) -> f32 {
    let mut a = (2 - d).to_f32_lossy() * FRAC_PI_4;
    while 0.0 > a {
        a += TAU;
    }
    a
}

fn rect_of(it: &PieMenuItem) -> (i32, i32, i32, i32) {
    (it.x, it.y, it.w, it.h)
}

#[test]
fn constants_match_the_binary() {
    // AddCls(-2033480920); the interface lookup 0x1AAD4A4A.
    assert_eq!(CLSID_GZWIN_PIE_MENU.cast_signed(), -2033480920);
    assert_eq!(IID_IGZWINPIEMENU, 447564362);
    // SendMsg codes 0x1AAD67D4..D9.
    assert_eq!(
        [
            PIE_NOTIFY_MOUSE_MOVE,
            PIE_NOTIFY_SELECTION_CHANGED,
            PIE_NOTIFY_ITEM_SELECTED,
            PIE_NOTIFY_CANCELLED,
            PIE_NOTIFY_CHARACTER,
            PIE_NOTIFY_KEY_DOWN
        ],
        [447571924, 447571925, 447571926, 447571927, 447571928, 447571929]
    );
    // d_100a23a70 = { 1, 2, 2, 4, 4, 8, 8, 8, 8 }.
    assert_eq!(DIRECTION_TABLE, [1, 2, 2, 4, 4, 8, 8, 8, 8]);
    // Init: SystemFont(0x68963C4C), SystemBMP(0xA8963EE8).
    assert_eq!(SYSTEM_FONT_PIE, 1754676300);
    assert_eq!(SYSTEM_BMP_PIE_BACKGROUND, -1466548504);
    // Float constants of Layout / CalcItem (bit patterns read from the binary).
    assert_eq!(ANGLE_STEP.to_bits(), 0x3F49_0FDB);
    assert_eq!(TWO_PI.to_bits(), 0x40C9_0FDB);
    assert_eq!(ANGLE_BELOW.to_bits(), 0x4049_0FDB);
    assert_eq!(ANGLE_ABOVE.to_bits(), 0x4116_CBE4);
}

#[test]
fn constructor_defaults_and_init() {
    let env = setup(&[]);
    // A freshly constructed menu starts with the default values { 8, 1, 0, 0 }.
    let p = WinPieMenu::new();
    assert_eq!(p.get_selection(), -1);
    assert_eq!((p.spoke_radius(), p.abbreviated(), p.get_max_radius(), p.get_auto_cancel()), (8, 1, 0, 0));
    assert_eq!(p.radii(), (40, 20));
    assert_eq!(p.end_mode(), 1);
    assert_eq!(p.colors(), (0, 0, 0));
    assert_eq!((p.get_inactive_radius(), p.direction_count(), p.get_popped_up()), (0, 0, false));
    assert!(p.get_font().is_none());
    // Init (through ChildAdd): the system font and the default colours.
    let f: Rc<dyn FontInterface> = env.font.clone();
    assert!(Rc::ptr_eq(&env.pie.get_font().unwrap(), &f));
    assert_eq!(env.pie.colors(), (0xB9B9D0, 0x00FFFF, 0xFFFFFF));
    assert_eq!(env.pie_win.get_fill_color_rgb(), 0x767676);
    assert!(env.pie_win.query_interface(IID_IGZWINPIEMENU));
    assert!(env.pie_win.query_interface(av_win::ids::IID_IGZWIN));
    assert!(env.pie_win.query_interface(av_win::ids::IID_GZWIN_BASE));
    assert!(pie_menu::as_pie_menu(&*env.pie_win).is_some());
    assert_eq!(env.pie.pi().to_bits(), PI.to_bits());
    // Init replaces a background that is set with the system bitmap.
    let sys: Rc<dyn BufferInterface> = MemBuffer::new(20, 10);
    services::wcm().unwrap().set_system_bmp(SYSTEM_BMP_PIE_BACKGROUND, Some(sys.clone()));
    let own: Rc<dyn BufferInterface> = MemBuffer::new(4, 4);
    let q = WinPieMenu::new();
    q.set_popup_background_buffer(Some(own));
    let qw: WinRef = q.clone();
    let pw: WinRef = env.parent.clone();
    pw.child_add(&qw);
    assert!(Rc::ptr_eq(&q.background().unwrap(), &sys));
    // ...but does not add one where there is none.
    let r = WinPieMenu::new();
    let rw: WinRef = r.clone();
    pw.child_add(&rw);
    assert!(r.background().is_none());
}

#[test]
fn layout_of_four_items() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    assert!(env.pie.layout());
    // Labels: TextArea (len * 6, 12) grown by 3 → w = 6 len + 6, h = 18.
    // Title "T": 12 x 18 at (-6, -9). No background: inactive radius 8,
    // spoke box (-8, -8, 8, 8). Four items → 4 directions (i * 2):
    //   i0 dir 0 (up):    (-(12 / 2), -(40 + 18)) = (-6, -58)
    //   i1 dir 2 (right): (40, -(18 / 2))          = (40, -9)
    //   i2 dir 4 (down):  (-(24 / 2), 40)          = (-12, 40)
    //   i3 dir 6 (left):  (-(40 + 30), -9)         = (-70, -9)
    // min = (-70, -58), max = (58, 58): centre (4 + 70, 4 + 58) = (74, 62),
    // size (58 + 8 + 70, 58 + 8 + 58) = (136, 124).
    assert_eq!(env.pie.direction_count(), 4);
    assert_eq!(env.pie.get_inactive_radius(), 8);
    assert_eq!((env.pie.get_popup_center_x(), env.pie.get_popup_center_y()), (74, 62));
    assert_eq!(env.pie.popup_size(), (136, 124));
    assert_eq!(env.pie.title_rect(), (68, 53, 12, 18));
    assert_eq!(env.pie.background_rect(), (74, 62, 0, 0));
    let items = env.pie.items();
    assert_eq!(rect_of(&items[0]), (68, 4, 12, 18));
    assert_eq!(rect_of(&items[1]), (114, 53, 18, 18));
    assert_eq!(rect_of(&items[2]), (62, 102, 24, 18));
    assert_eq!(rect_of(&items[3]), (4, 53, 30, 18));
    for (i, d) in [(0, 0), (1, 2), (2, 4), (3, 6)] {
        assert_eq!(items[i].angle.to_bits(), dir_angle(d).to_bits(), "item {i}");
    }
    assert_eq!(items[0].angle.to_bits(), FRAC_PI_2.to_bits());
    // ReLayout: centred on the press point (0, 0 here).
    assert!(env.pie.re_layout());
    assert_eq!(env.pie_win.get_area(), Rect::new(-74, -62, 62, 62));
    assert_eq!((env.pie.get_popup_x(), env.pie.get_popup_y()), (-74, -62));
}

#[test]
fn layout_of_ten_items_stacks_the_extra_ones() {
    let env = setup(&["XX"; 10]);
    env.pie.set_first_direction(1);
    env.pie.layout();
    // 8 directions, item i at direction (i + 1) & 7 (each label 18 x 18):
    //   d1 (r2, -(r2 + h)) = (20, -38)   d2 (r1, -h/2) = (40, -9)
    //   d3 (r2, r2) = (20, 20)            d4 (-w/2, r1) = (-9, 40)
    //   d5 (-(r2 + w), r2) = (-38, 20)    d6 (-(r1 + w), -h/2) = (-58, -9)
    //   d7 (-r2 - w, -r2 - h) = (-38, -38) d0 (-w/2, -(r1 + h)) = (-9, -58)
    // i8 (first even extra): above items[firstDirection & 7] = items[1]:
    //   y = -9 - 18 = -27; i9 (first odd): below items[(1 + 4) & 7] =
    //   items[5]: y = -9 + 18 = 9; both x = -w/2 = -9.
    // min (-58, -58), max (58, 58): centre (62, 62), size (124, 124).
    assert_eq!(env.pie.direction_count(), 8);
    assert_eq!((env.pie.get_popup_center_x(), env.pie.get_popup_center_y()), (62, 62));
    assert_eq!(env.pie.popup_size(), (124, 124));
    let raw =
        [(20, -38), (40, -9), (20, 20), (-9, 40), (-38, 20), (-58, -9), (-38, -38), (-9, -58), (-9, -27), (-9, 9)];
    let items = env.pie.items();
    for (i, (x, y)) in raw.iter().enumerate() {
        assert_eq!((items[i].x, items[i].y), (x + 62, y + 62), "item {i}");
        assert_eq!((items[i].w, items[i].h), (18, 18));
    }
    // The bound is 8, not `items.len()`, so the slice stays.
    for (i, item) in items[..8].iter().enumerate() {
        assert_eq!(item.angle.to_bits(), dir_angle(((i + 1) & 7).trunc::<i32>()).to_bits(), "item {i}");
    }
    assert_eq!(items[8].angle.to_bits(), ANGLE_ABOVE.to_bits());
    assert_eq!(items[9].angle.to_bits(), ANGLE_BELOW.to_bits());
}

#[test]
fn direction_counts_by_item_count() {
    // One item: 2 directions (i * 4 → up); three: 4 (i * 2); five: 8.
    let env = setup(&["A"]);
    env.pie.layout();
    assert_eq!(env.pie.direction_count(), 2);
    assert_eq!(env.pie.item(0).unwrap().angle.to_bits(), dir_angle(0).to_bits());
    env.pie.insert_string("B", None);
    env.pie.layout();
    assert_eq!(env.pie.direction_count(), 2);
    assert_eq!(env.pie.item(1).unwrap().angle.to_bits(), dir_angle(4).to_bits());
    env.pie.insert_string("C", None);
    env.pie.layout();
    assert_eq!(env.pie.direction_count(), 4);
    env.pie.insert_string("D", None);
    env.pie.insert_string("E", None);
    env.pie.layout();
    assert_eq!(env.pie.direction_count(), 8);
    // A background sets the inactive radius to max(w, h) / 2 once.
    let env = setup(&["A"]);
    let bg: Rc<dyn BufferInterface> = MemBuffer::new(30, 50);
    env.pie.set_popup_background_buffer(Some(bg));
    env.pie.layout();
    assert_eq!(env.pie.get_inactive_radius(), 25);
    let (_, _, bw, bh) = env.pie.background_rect();
    assert_eq!((bw, bh), (30, 50));
}

#[test]
fn calc_item_hit_test_and_sectors() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, 1);
    // Popup at (400 - 74, 300 - 62).
    assert_eq!((env.pie.get_popup_x(), env.pie.get_popup_y()), (326, 238));
    assert_eq!(env.pie_win.get_area(), Rect::new(326, 238, 462, 362));
    assert!(!env.pie.is_repositioned());
    let p = &env.pie;
    // The press point: distance 0 < 1.
    assert_eq!(p.calc_item(74, 62), -1);
    assert_eq!(p.get_distance(), 0.0);
    // Inside item 0's rect (68..80, 4..22).
    assert_eq!(p.calc_item(74, 12), 0);
    // Sectors: v = (atan2f(dx, -dy) + fd * -PI/4) * 4 / 2PI + 0.5.
    assert_eq!(p.calc_item(74, 30), 0);
    assert_eq!(p.get_direction(), 0.0);
    assert_eq!(p.calc_item(100, 62), 1);
    assert_eq!(p.get_distance(), 26.0);
    assert!((p.get_direction() - FRAC_PI_2).abs() < 1e-6);
    assert_eq!(p.calc_item(74, 90), 2);
    assert_eq!(p.calc_item(50, 62), 3);
    // Inside the inactive radius: -1 and the direction reset to 0.
    assert_eq!(p.calc_item(78, 62), -1);
    assert_eq!(p.get_direction(), 0.0);
    // A disabled item is neither hit nor picked.
    p.enable_item(1, false);
    assert_eq!(p.calc_item(100, 62), -1);
    assert_eq!(p.calc_item(120, 60), -1);
    p.enable_item(1, true);
    // The max radius is checked after the rects.
    p.set_max_radius(30);
    assert_eq!(p.calc_item(74, 20), 0);
    assert_eq!(p.calc_item(74, 25), -1);
    p.set_max_radius(0);
    // The first direction rotates the sectors by PI/4 each.
    p.set_first_direction(1);
    assert_eq!(p.calc_item(94, 42), 0, "PI/4 → v = 0.5");
    assert_eq!(p.calc_item(94, 82), 1, "3PI/4 → v = 1.5");
    // Out-of-range enable does nothing.
    p.enable_item(9, false);
    p.enable_item(-1, false);
    assert_eq!(p.get_item_count(), 4);
}

#[test]
fn set_selection_clamps_and_notifies() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let h = env.h();
    env.pie.set_selection(10, false);
    assert_eq!(env.pie.get_selection(), 3);
    env.pie.set_selection(-5, false);
    assert_eq!(env.pie.get_selection(), 0);
    env.pie.set_selection(-1, false);
    assert_eq!(env.pie.get_selection(), -1);
    assert_eq!(env.cmds(), vec![(PIE_NOTIFY_SELECTION_CHANGED, h); 3]);
    env.parent.cmds.borrow_mut().clear();
    // With notify: SELECTION_CHANGED then ITEM_SELECTED / CANCELLED.
    env.pie.set_selection(2, true);
    env.pie.set_selection(-1, true);
    assert_eq!(
        env.codes(),
        vec![
            PIE_NOTIFY_SELECTION_CHANGED,
            PIE_NOTIFY_ITEM_SELECTED,
            PIE_NOTIFY_SELECTION_CHANGED,
            PIE_NOTIFY_CANCELLED
        ]
    );
    // GetCurItemCenter: x + w / 2, y + h / 2.
    env.pie.layout();
    env.pie.set_selection(1, false);
    assert_eq!((env.pie.get_cur_item_center_x(), env.pie.get_cur_item_center_y()), (123, 62));
    // No items: everything clamps to -1.
    env.pie.clear();
    assert_eq!(env.pie.get_selection(), -1);
    env.pie.set_selection(2, false);
    assert_eq!(env.pie.get_selection(), -1);
    assert_eq!((env.pie.get_cur_item_center_x(), env.pie.get_cur_item_center_y()), (0, 0));
}

/// Runs Popup with the given events queued on the canvas (and a Quit as a
/// safety net, so a popup that never ends cannot hang the test).
fn run_popup(env: &Env, events: Vec<CanvasEvent>, x: i32, y: i32, click_mode: i32, end_mode: i32) -> i32 {
    let (q, sender) = WinEventQueue::new();
    env.wm.set_canvas(Some(q.clone()));
    for e in events {
        q.push(e);
    }
    sender.send(CanvasEvent::Quit);
    env.wm.set_cursor_position(x, y);
    env.pie.popup(x, y, click_mode, end_mode)
}

fn ev_mouse(kind: u32, x: i32, y: i32, key_flags: u32) -> CanvasEvent {
    CanvasEvent::Mouse { kind, x, y, key_flags, wheel: 0 }
}

#[test]
fn popup_press_drag_release_selects() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let h = env.h();
    let r = run_popup(
        &env,
        vec![ev_mouse(msg::MOUSE_MOVE, 400, 250, key_flags::LBUTTON), ev_mouse(msg::MOUSE_UP_L, 400, 250, 0)],
        400,
        300,
        0,
        1,
    );
    // EndPopup(0) posted EndModal(this, 0): DoModalWin's result.
    assert_eq!(r, 0);
    assert_eq!(
        env.cmds(),
        vec![
            (PIE_NOTIFY_MOUSE_MOVE, h),        // BeginPopupWindow's move (centre: -1)
            (PIE_NOTIFY_SELECTION_CHANGED, h), // PopupBegin's SetSelection(-1, false)
            (PIE_NOTIFY_SELECTION_CHANGED, h), // move onto item 0
            (PIE_NOTIFY_MOUSE_MOVE, h),
            (PIE_NOTIFY_MOUSE_MOVE, h),        // the release's move
            (PIE_NOTIFY_SELECTION_CHANGED, h), // SetSelection(0, true)
            (PIE_NOTIFY_ITEM_SELECTED, h),
        ]
    );
    assert_eq!(env.pie.get_selection(), 0);
    assert!(!env.pie.get_popped_up());
    assert!(!env.pie.is_tracking());
    // Leaving the popup event loop keeps the window capturing input, and the window stays visible;
    // the caller hides it.
    assert!(env.pie.in_event_loop());
    assert!(env.wm.get_capture().is_some_and(|c| c.win().handle() == h));
    assert!(env.pie_win.is_visible());
}

#[test]
fn popup_escape_cancels() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let h = env.h();
    let r = run_popup(
        &env,
        vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 }],
        400,
        300,
        0,
        1,
    );
    // EndPopup(-1): the code travels sign-extended and comes back as -1.
    assert_eq!(r, -1);
    assert_eq!(
        env.cmds(),
        vec![(PIE_NOTIFY_MOUSE_MOVE, h), (PIE_NOTIFY_SELECTION_CHANGED, h), (PIE_NOTIFY_CANCELLED, 27)]
    );
    assert_eq!(env.pie.get_selection(), -1);
}

#[test]
fn popup_click_mode_abbreviated_press_selects() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let h = env.h();
    let r = run_popup(
        &env,
        vec![ev_mouse(msg::MOUSE_MOVE, 430, 300, 0), ev_mouse(msg::MOUSE_DOWN_L, 430, 300, key_flags::LBUTTON)],
        400,
        300,
        1,
        1,
    );
    // The move picks sector 1 (dx = 30, dy = 0); in click mode with
    // `abbreviated` the press acts as the release and selects.
    assert_eq!(r, 1);
    assert_eq!(
        env.cmds(),
        vec![
            (PIE_NOTIFY_MOUSE_MOVE, h),
            (PIE_NOTIFY_SELECTION_CHANGED, h),
            (PIE_NOTIFY_SELECTION_CHANGED, h),
            (PIE_NOTIFY_MOUSE_MOVE, h),
            (PIE_NOTIFY_MOUSE_MOVE, h),
            (PIE_NOTIFY_SELECTION_CHANGED, h),
            (PIE_NOTIFY_ITEM_SELECTED, h),
        ]
    );
    assert!(!env.pie.shows_selected(), "cleared by the press");
}

#[test]
fn release_in_the_centre_enters_click_mode() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let r = run_popup(
        &env,
        vec![
            ev_mouse(msg::MOUSE_UP_L, 400, 300, 0),
            ev_mouse(msg::MOUSE_MOVE, 400, 340, 0),
            ev_mouse(msg::MOUSE_UP_L, 400, 340, 0),
        ],
        400,
        300,
        0,
        1,
    );
    // The first release is inside the inactive radius: click mode; the
    // second (over item 2's rect) selects.
    assert_eq!(r, 2);
    let (mv, ch, sel) = (PIE_NOTIFY_MOUSE_MOVE, PIE_NOTIFY_SELECTION_CHANGED, PIE_NOTIFY_ITEM_SELECTED);
    assert_eq!(env.codes(), vec![mv, ch, mv, ch, mv, mv, ch, sel]);
    assert!(env.pie.is_click_mode());
}

#[test]
fn begin_popup_window_moves_the_popup_into_the_parent() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    // Off the top-left: moved to (0, 0), the press point moves with it.
    env.wm.set_cursor_position(10, 10);
    env.pie.begin_popup_window(10, 10, 0, 1);
    assert_eq!((env.pie.get_popup_x(), env.pie.get_popup_y()), (0, 0));
    assert_eq!((env.pie.get_popup_down_x(), env.pie.get_popup_down_y()), (74, 62));
    assert!(env.pie.is_repositioned());
    assert_eq!(env.pie_win.get_area(), Rect::new(0, 0, 136, 124));
    assert!(env.pie.get_popped_up() && env.pie.is_tracking());
    // Repositioned: tracking reads the cursor, not the message point.
    env.wm.set_cursor_position(60, 120);
    env.pie.on_mouse_move(0, 0, 0);
    assert_eq!(env.pie.get_selection(), 2);
    // Off the bottom-right: (800 - 136, 600 - 124).
    env.pie.begin_popup_window(790, 590, 0, 1);
    assert_eq!((env.pie.get_popup_x(), env.pie.get_popup_y()), (664, 476));
    assert_eq!((env.pie.get_popup_down_x(), env.pie.get_popup_down_y()), (738, 538));
    // Only x out: the y fit still moves the press point (repositioned).
    env.pie.begin_popup_window(10, 300, 0, 1);
    assert_eq!((env.pie.get_popup_x(), env.pie.get_popup_y()), (0, 238));
    assert_eq!((env.pie.get_popup_down_x(), env.pie.get_popup_down_y()), (74, 300));
    // Fits: unchanged.
    env.pie.begin_popup_window(400, 300, 1, 0);
    assert!(!env.pie.is_repositioned());
    assert_eq!((env.pie.get_popup_down_x(), env.pie.get_popup_down_y()), (400, 300));
    assert!(env.pie.is_click_mode() && env.pie.shows_selected());
    assert_eq!(env.pie.end_mode(), 0);
}

#[test]
fn item_buttons_are_placed_in_the_parent() {
    let env = setup(&[]);
    let btn: WinRef = av_win::win::new_gzwin();
    btn.set_area(0, 0, 30, 20);
    env.pie.insert_string("", Some(&btn));
    env.pie.enable_item(0, false);
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, 1);
    // One item: 2 directions, up: (-(30 / 2), -(40 + 20)) = (-15, -60);
    // min (-15, -60), max (15, 9): centre (19, 64), size (38, 77).
    assert_eq!((env.pie.get_popup_center_x(), env.pie.get_popup_center_y()), (19, 64));
    assert_eq!(rect_of(&env.pie.item(0).unwrap()), (4, 4, 30, 20));
    // Popup at (381, 236): the button at (385, 240), in the parent, with
    // ENABLED from the item.
    assert_eq!(btn.get_area(), Rect::new(385, 240, 415, 260));
    assert!(btn.get_parent_win().is_some_and(|p| p.win().handle() == env.parent.win().handle()));
    assert!(!btn.is_enabled());
    env.pie.end_popup_window();
    assert!(btn.get_parent_win().is_none());
    assert!(!env.pie.get_popped_up());
}

#[test]
fn auto_cancel_past_the_max_radius() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    let h = env.h();
    env.pie.set_auto_cancel(1);
    env.pie.set_max_radius(30);
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, 1);
    env.parent.cmds.borrow_mut().clear();
    // (114, 102): over no rect, 56.6 from the centre > 30.
    env.pie.on_mouse_move(114, 102, 0);
    assert_eq!(
        env.cmds(),
        vec![(PIE_NOTIFY_SELECTION_CHANGED, h), (PIE_NOTIFY_CANCELLED, h), (PIE_NOTIFY_MOUSE_MOVE, h)]
    );
    // EndPopup outside PopupEventLoop: PopupEnd → EndPopupWindow.
    assert!(!env.pie.get_popped_up());
}

#[test]
fn keys_characters_and_right_button() {
    let env = setup(&["A", "BB"]);
    let h = env.h();
    let mut m = Message::new(msg::CHARACTER, 0xE9, 0, 0);
    assert!(!env.pie_win.do_message(&mut m));
    assert!(!env.pie.on_key_down(65, 0));
    assert!(!env.pie.on_mouse_down_r(1, 1, 0));
    assert!(!env.pie.on_mouse_up_r(1, 1, 0));
    env.pie.set_selection(1, false);
    assert!(env.pie.on_key_down(vk::ESCAPE, 0));
    assert_eq!(env.pie.get_selection(), -1);
    assert_eq!(
        env.cmds(),
        vec![
            // (char)0xE9 sign-extended to 32 bits.
            (PIE_NOTIFY_CHARACTER, 0xFFFF_FFE9),
            (PIE_NOTIFY_KEY_DOWN, 65),
            (PIE_NOTIFY_SELECTION_CHANGED, h),
            (PIE_NOTIFY_CANCELLED, 27),
        ]
    );
    // End mode < 0: PopupEnd leaves the popup window alone.
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, -1);
    env.pie.end_popup();
    assert!(env.pie.get_popped_up());
}

#[test]
fn paint_draws_framed_labels() {
    let env = setup(&["A", "BB", "CCC", "DDDD"]);
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, 1);
    env.font.drawn.borrow_mut().clear();
    let soft = env.gs.screen.soft_context();
    soft.take_log();
    env.wm.plot();
    let log = soft.take_log();
    let at = log.iter().position(|s| s == "OffsetAbsolute(326,238)").expect("pie plotted");
    let resume = at + log[at..].iter().position(|s| s == "Resume").unwrap();
    // DrawLabelFrame(fill RGB 0x767676, 68, 53, 12, 18) for the title: the
    // inner fill, then top/bottom/left/right strips inset 1, then inset 3
    // one pixel further out.
    let title_frame = [
        "SetColor(0x767676)",
        "Fill(70,55,78,69)",
        "Fill(71,54,77,55)",
        "Fill(71,69,77,70)",
        "Fill(69,56,70,68)",
        "Fill(78,56,79,68)",
        "Fill(73,53,75,54)",
        "Fill(73,70,75,71)",
        "Fill(68,58,69,66)",
        "Fill(79,58,80,66)",
    ];
    assert_eq!(&log[resume + 1..resume + 1 + title_frame.len()], &title_frame[..]);
    // Five framed labels (title + 4 items): SetColor + 9 fills each.
    let fills = log[resume..].iter().take_while(|s| *s != "Suspend").filter(|s| s.starts_with("Fill(")).count();
    assert_eq!(fills, 45);
    // Text at (x + 3, y + 3) of each label.
    assert_eq!(
        env.font.drawn.borrow().clone(),
        vec![
            (71, 56, "T".to_string()),
            (71, 7, "A".into()),
            (117, 56, "BB".into()),
            (65, 105, "CCC".into()),
            (7, 56, "DDDD".into())
        ]
    );
    // The font colour is restored after each label.
    assert_eq!(env.font.get_font_color(), 0xFFFF_FFFF);
}

/// Records the owner-draw calls; `measure_title` gives 40 x 20, item text is
/// moved 10 pixels right.
struct OwnerDraw {
    calls: RefCell<Vec<String>>,
}

impl WinPieMenuOwnerDraw for OwnerDraw {
    fn measure_item(&self, _m: &WinPieMenu, index: u32, item: &PieMenuItem, _rect: &mut Rect) -> bool {
        self.calls.borrow_mut().push(format!("measure_item {index} {}", item.text));
        false
    }
    fn measure_title(&self, _m: &WinPieMenu, title: &str, rect: &mut Rect) -> bool {
        self.calls.borrow_mut().push(format!("measure_title {title}"));
        *rect = Rect::new(0, 0, 40, 20);
        true
    }
    fn draw_item(
        &self,
        _m: &WinPieMenu,
        index: u32,
        title: &str,
        x: i32,
        y: i32,
        _w: i32,
        _h: i32,
        color: u32,
        _fill: u32,
    ) -> bool {
        self.calls.borrow_mut().push(format!("draw_item {index} {title} {x},{y} {color:#x}"));
        false
    }
    fn item_text_offset(&self, _m: &WinPieMenu, index: i32, _item: &PieMenuItem, dx: &mut i32, _dy: &mut i32) {
        self.calls.borrow_mut().push(format!("item_text_offset {index}"));
        *dx += 10;
    }
    fn post_draw_item(
        &self,
        _m: &WinPieMenu,
        index: u32,
        _title: &str,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _color: u32,
        _fill: u32,
    ) {
        self.calls.borrow_mut().push(format!("post_draw_item {index}"));
    }
    fn draw_title(&self, _m: &WinPieMenu, title: &str, x: i32, y: i32, w: i32, h: i32, color: u32, _fill: u32) -> bool {
        self.calls.borrow_mut().push(format!("draw_title {title} {x},{y},{w},{h} {color:#x}"));
        false
    }
    fn title_text_offset(&self, _m: &WinPieMenu, _dx: &mut i32, _dy: &mut i32) {
        self.calls.borrow_mut().push("title_text_offset".into());
    }
    fn post_draw_title(
        &self,
        _m: &WinPieMenu,
        _title: &str,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _color: u32,
        _fill: u32,
    ) {
        self.calls.borrow_mut().push("post_draw_title".into());
    }
}

#[test]
fn owner_draw_call_order_and_colours() {
    let env = setup(&["A", "BB"]);
    let od = Rc::new(OwnerDraw { calls: RefCell::new(Vec::new()) });
    let odd: Rc<dyn WinPieMenuOwnerDraw> = od.clone();
    assert!(env.pie.set_owner_draw(Some(odd)));
    env.wm.set_cursor_position(400, 300);
    env.pie.begin_popup_window(400, 300, 0, 1);
    // Layout: the title measure (40 x 20, no padding), then each item.
    assert_eq!(
        od.calls.borrow().clone(),
        vec!["measure_title T".to_string(), "measure_item 0 A".into(), "measure_item 1 BB".into()]
    );
    let (_, _, tw, th) = env.pie.title_rect();
    assert_eq!((tw, th), (40, 20));
    // Item 1 current (highlight, show_selected is off), item 0 lowlight.
    env.pie.set_selection(1, false);
    od.calls.borrow_mut().clear();
    env.font.drawn.borrow_mut().clear();
    env.wm.plot();
    let (tx, ty, tw, th) = env.pie.title_rect();
    let items = env.pie.items();
    assert_eq!(
        od.calls.borrow().clone(),
        vec![
            format!("draw_title T {tx},{ty},{tw},{th} 0xffffff"),
            "title_text_offset".to_string(),
            "post_draw_title".into(),
            // draw_item gets the title string, not the item's (original).
            format!("draw_item 0 T {},{} 0xb9b9d0", items[0].x, items[0].y),
            "item_text_offset 0".into(),
            "post_draw_item 0".into(),
            format!("draw_item 1 T {},{} 0xffff", items[1].x, items[1].y),
            "item_text_offset 1".into(),
            "post_draw_item 1".into(),
        ]
    );
    // The item text was moved by the owner draw.
    assert_eq!(env.font.drawn.borrow()[1], (items[0].x + 13, items[0].y + 3, "A".to_string()));
}

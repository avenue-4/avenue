use super::*;

fn key_envelope(sub: u64, key: u64, mods: u64) -> Message {
    let inner = Rc::new(RefCell::new(Message::new(5, key, mods, 0)));
    Message::new(26, 0, sub, 0).with_payload(av_win::message::WinPayload::Envelope(inner))
}

/// Only the key filter envelope (26 / 5) with modifier bit 0 and key 3 or 0x13 triggers; every
/// other message is let through (false). Without a window manager the trigger still answers true
/// (it consumed the key) and makes nothing.
#[test]
fn hot_key_trigger() {
    let f = WinSpyHotKeyFilter::new();
    assert!(f.do_message(None, &mut key_envelope(5, 0x13, 1)));
    assert!(f.do_message(None, &mut key_envelope(5, 0x03, 0x81)));
    assert!(!f.do_message(None, &mut key_envelope(5, 0x13, 2)), "no modifier bit");
    assert!(!f.do_message(None, &mut key_envelope(5, 0x14, 1)), "another key");
    assert!(!f.do_message(None, &mut key_envelope(4, 0x13, 1)), "another sub type");
    let mut m = key_envelope(5, 0x13, 1);
    m.msg_type = 27;
    assert!(!f.do_message(None, &mut m), "the post envelope");
    let mut bare = Message::new(26, 0, 5, 0);
    assert!(!f.do_message(None, &mut bare), "no key message behind it");
}

/// `ToolsInstallWinSpyHotKey`: the filter goes to the window manager's key filters once and
/// answers the hot key through `RunKeyFilters`.
#[test]
fn installed_on_the_window_manager() {
    let wm = av_win::mgr::WindowManager::new();
    av_win::services::set_wm(Some(wm.clone()));
    crate::app::tools_director::install_win_spy_hot_key();
    let mut hit = key_envelope(5, 0x13, 1);
    assert!(wm.run_key_filters(&mut hit));
    let mut miss = key_envelope(5, 0x41, 1);
    assert!(!wm.run_key_filters(&mut miss));
    av_win::services::set_wm(None);
}

use av_win::controls::grid::{WinGridInterface, as_grid};

struct Teardown;
impl Drop for Teardown {
    fn drop(&mut self) {
        av_win::services::clear_all();
    }
}

/// A frame with `proc_` as its procedure under the main window (the spy's own sub-frame path): Init reaches the procedure.
fn frame_with(main: &WinRef, p: Rc<dyn WinProcInterface>) -> WinRef {
    open_sub_frame(main, p).expect("frame")
}

fn cell(grid: &WinRef, col: i32, row: i32) -> String {
    as_grid(&**grid).unwrap().get_cell_text_value(col, row).unwrap_or_default()
}

/// Names and data of the `CapturedMessage` types.
#[test]
fn describe_message_rows() {
    let m = |t, a, b, c| describe_message(&Message::new(t, a, b, c));
    assert_eq!(m(1, 0, 0, 0), Some(("ChildDelete".into(), String::new())));
    assert_eq!(m(3, 1, 2, 3).unwrap(), ("Command".into(), "00000001, 00000002, 00000003".into()));
    assert_eq!(m(4, 65, 0, 0x10).unwrap().1, "char = 'A' (41), srcWin = 0x10");
    assert_eq!(m(5, 0x41, 2, 0).unwrap(), ("KeyDown".into(), "key = 41, mod = 2, srcWin = 0x0".into()));
    assert_eq!(m(7, 10, u64::from((-5i32).cast_unsigned()), 0).unwrap(), ("MouseDownL".into(), "10, -5".into()));
    assert_eq!(m(14, 1, 2, (0xff_u64 << 16) | 0xfffe).unwrap().1, "1, 2, mods=ff, zDelta=-2");
    assert_eq!(m(15, 0x20, 7, 0).unwrap().1, "child=0x20, code=7");
    assert_eq!(m(18, 0x30, 0, 0).unwrap(), ("CaptureChanged".into(), "lostTo = 0x30".into()));
    assert_eq!(m(25, 0, 0, 0).unwrap().0, "WinMoveEnd");
    for t in [13, 21, 22] {
        assert!(m(t, 0, 0, 0).is_none());
    }
    assert_eq!(m(0xABCD, 1, 2, 3).unwrap(), ("0000abcd".into(), "00000001, 00000002, 00000003".into()));
}

/// The log window watches a window. Each message it receives becomes a row, except those with no row, which leave the counter alone. The filter is detached when the log goes away or Detach runs.
#[test]
fn message_log_watches_a_window() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let target = frame_with(&main, Rc::new(DummyProc));
    let log = WinProcSpyMessages::new(Some(&target));
    let lw = frame_with(&main, log.clone());
    assert_eq!(lw.get_caption(), format!("GZMessages: {}", ptr_text(Some(&target))));
    assert!(lw.get_param(OWN_WINDOW_PROPERTY).is_some());
    let grid = log.grid().expect("grid");
    assert_eq!(cell(&grid, 0, 0), "#");
    assert_eq!(cell(&grid, 1, 0), "Type");
    assert_eq!(cell(&grid, 2, 0), "Data");
    let f = log.filter().expect("filter");
    assert!(f.is_attached());
    let mut m = Message::new(16, 0x44, 0, 0);
    assert!(!f.do_message(Some(&target), &mut m));
    assert_eq!(
        (cell(&grid, 0, 1), cell(&grid, 1, 1), cell(&grid, 2, 1)),
        ("1".into(), "KillFocus".into(), "lostTo = 0x44".into())
    );
    f.do_message(None, &mut Message::new(13, 0, 0, 0));
    assert_eq!(log.rows(), 1, "type 13 logs nothing");
    f.do_message(None, &mut Message::new(20, 0, 0, 0));
    assert_eq!(log.rows(), 2);
    f.detach();
    assert!(!f.is_attached());
    f.do_message(None, &mut Message::new(20, 0, 0, 0));
    assert_eq!(log.rows(), 2, "detached filters pass the message on unseen");
}

struct DummyProc;
impl WinProcInterface for DummyProc {
    fn do_win_msg(
        &self,
        _w: &dyn WinInterface,
        t: u32,
        _a: u64,
        _b: u64,
        _c: u64,
        _o: Option<&av_win::message::WinPayload>,
    ) -> bool {
        t == MSG_INIT
    }
}

/// On Paint-begin, a watched window that has been destroyed drops the filter.
#[test]
fn message_log_drops_filter_of_dead_window() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let target = frame_with(&main, Rc::new(DummyProc));
    let log = WinProcSpyMessages::new(Some(&target));
    let lw = frame_with(&main, log.clone());
    assert!(log.filter().is_some());
    assert!(!log.do_win_msg(&*lw, MSG_PAINT_BEGIN, 0, 0, 0, None), "goes on");
    assert!(log.filter().is_some(), "still valid");
    main.child_delete(&target);
    wm.destroy_window_absolute(&target);
    drop(target);
    log.check();
    assert!(log.filter().is_none());
}

#[test]
fn property_sheet_rows() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let target = frame_with(&main, Rc::new(DummyProc));
    target.set_id(0x1234);
    target.set_area(10, 20, 110, 70);
    let sheet = WinProcShowProperties::new(&target, None);
    let sw = frame_with(&main, sheet.clone());
    assert_eq!(sw.get_caption(), format!("GZWin: {}", ptr_text(Some(&target))));
    let g = sheet.grid().expect("grid");
    assert_eq!(cell(&g, 0, 0), "GZPaint()");
    // The Break button sits in column 1 of row 0.
    let btn = as_grid(&*g).unwrap().get_cell_window(1, 0).expect("break button");
    assert_eq!((btn.get_caption(), btn.get_id()), ("Break".into(), BREAK_BUTTON_ID));
    let mut rows = Vec::new();
    for r in 1..sheet.rows() {
        rows.push((cell(&g, 0, r), cell(&g, 1, r)));
    }
    let get = |n: &str| rows.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap();
    assert_eq!(get("ID"), "00001234");
    let a = target.get_area();
    assert_eq!(get("RelPos"), format!("{}, {}", a.left, a.top));
    assert_eq!(get("Size"), format!("{}, {}", a.right - a.left, a.bottom - a.top));
    assert_eq!(get("Visible"), if target.get_flag(1) { "Yes" } else { "No" });
    let names: Vec<_> = rows.iter().map(|r| r.0.as_str()).filter(|n| !n.is_empty()).collect();
    for n in tools::spy::SPY_PROPERTY_ITEMS {
        assert!(names.contains(&n), "{n}");
    }
    // The Break button puts the self removing filter on the target; type 22 removes it.
    assert!(sheet.do_win_msg(&*sw, 3, 678582774, u64::from(BREAK_BUTTON_ID), 0, None));
    assert!(!sheet.do_win_msg(&*sw, 3, 1, u64::from(BREAK_BUTTON_ID), 0, None), "other commands pass");
    assert!(!sheet.do_win_msg(&*sw, 3, 678582774, 5, 0, None));
}

/// The break filter is removed by the first type 22 message.
#[test]
fn break_filter_removes_itself_on_type_22() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let b = WinSpyMessageFilterBreak::new(&main);
    assert!(b.is_attached());
    assert!(!b.do_message(None, &mut Message::new(21, 0, 0, 0)));
    assert!(b.is_attached());
    assert!(!b.do_message(None, &mut Message::new(22, 0, 0, 0)));
    assert!(!b.is_attached());
}

/// The whole frame: Init builds the controls and caption, Paint-begin builds the tree from the
/// live windows and the status lines, `JumpToWindow` selects a window's node.
#[test]
fn spy_frame_builds_tree_and_status() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let other = frame_with(&main, Rc::new(DummyProc));
    other.set_id(0x77);
    let spy = WinProcSpy::new(false);
    let fw = frame_with(&main, spy.clone());
    assert_eq!(fw.get_caption(), "GZSpy++");
    assert!(
        spy.tree().is_some()
            && spy.mouse_text().is_some()
            && spy.keyboard_text().is_some()
            && spy.capture_text().is_some()
    );
    assert!(!spy.do_win_msg(&*fw, av_win::controls::r#gen::msg_type::PAINT_BEGIN, 0, 0, 0, None));
    // main + other; the spy's own frame is not listed (windowCheckCallback skips it).
    assert!(spy.node_count() >= 2);
    let tree_w = spy.tree().unwrap();
    let tv = av_win::controls::tree_view::as_tree_view(&*tree_w).unwrap();
    assert!(tv.get_node_children_count(0) > 0);
    assert!(spy.keyboard_text().unwrap().get_caption().starts_with("Keyboard: "), "the frame took the focus");
    assert_eq!(spy.capture_text().unwrap().get_caption(), "Capture: none");
    assert!(spy.mouse_text().unwrap().get_caption().starts_with("Mouse: "));
    // Nothing changed: a second pass keeps the list.
    let n = spy.node_count();
    spy.update_tree();
    assert_eq!(spy.node_count(), n);
    // JumpToWindow selects the node.
    spy.jump_to_window(&other);
    assert!(tv.get_selection() >= 0);
    let user = tv.get_node_user_data(tv.get_selection()) as u64;
    assert_eq!(user, other.win().handle());
    // A window added later makes the next pass rebuild.
    let third = frame_with(&main, Rc::new(DummyProc));
    spy.update_tree();
    assert!(spy.node_count() > n);
    drop(third);
    // The to-front message pulls the frame up.
    assert!(spy.do_win_msg(&*fw, MSG_SPY_TO_FRONT, 0, 0, 0, None));
}

/// The tree's double click opens the message log of the selected window, and the right click opens its property sheet. Both are siblings of the frame.
#[test]
fn spy_tree_actions_open_sub_frames() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let other = frame_with(&main, Rc::new(DummyProc));
    let spy = WinProcSpy::new(false);
    let fw = frame_with(&main, spy.clone());
    spy.update_tree();
    // No selection: handled, nothing opens.
    let before = main.get_child_count();
    assert!(spy.do_win_msg(&*fw, 0x1AF5_A13B, 0, 0, 0, None));
    assert_eq!(main.get_child_count(), before);
    spy.jump_to_window(&other);
    assert!(spy.do_win_msg(&*fw, 0x1AF5_A13B, 0, 0, 0, None));
    assert_eq!(main.get_child_count(), before + 1);
    assert!(spy.do_win_msg(&*fw, 0x1AF5_A13E, 0, 0, 0, None));
    assert_eq!(main.get_child_count(), before + 2);
    // Other messages and the Find button of another ID are not its business.
    assert!(!spy.do_win_msg(&*fw, 3, 678582774, 1, 0, None));
    assert!(!spy.do_win_msg(&*fw, 12345, 0, 0, 0, None));
}

/// Before Init, the user area is only stored; the area-changed handler returns false. After Init, the tree takes the area minus the status lines and button.
#[test]
fn spy_user_area() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let spy = WinProcSpy::new(false);
    let r = Rect::new(0, 0, 300, 200);
    assert!(!spy.on_user_area_changed(r, r));
    let _fw = frame_with(&main, spy.clone());
    assert!(spy.on_user_area_changed(r, r));
    let tree = spy.tree().unwrap();
    let (hm, hk, hc) =
        (spy.mouse_text().unwrap().get_h(), spy.keyboard_text().unwrap().get_h(), spy.capture_text().unwrap().get_h());
    let hb = 0.max(spy.find_btn.borrow().as_ref().unwrap().get_h());
    assert_eq!(tree.get_b(), 200 - hm - hk - hc - hb);
    assert_eq!(spy.capture_text().unwrap().get_b(), 200);
}

/// The finder: the mouse move picks the window under the cursor, and the mouse up releases the capture.
#[test]
fn finder_follows_the_cursor() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let target = frame_with(&main, Rc::new(DummyProc));
    target.set_area(100, 100, 200, 200);
    let finder = WinSpyFinder::new();
    let fw: WinRef = finder.clone();
    main.child_add(&fw);
    assert!(wm.get_capture().is_some_and(|c| Rc::ptr_eq(&c, &fw)), "Init takes the capture");
    assert_eq!(fw.get_area().right, 800);
    assert!(finder.on_mouse_move(150, 150, 0));
    assert!(Rc::ptr_eq(&finder.hover().unwrap(), &target));
    assert!(fw.get_flag(1), "visible again");
    assert!(finder.on_mouse_move(700, 500, 0));
    assert!(Rc::ptr_eq(&finder.hover().unwrap(), &main), "the main window when nothing is there");
    assert!(finder.on_mouse_up_l(0, 0, 0));
    assert!(wm.get_capture().is_none());
    assert!(finder.on_paint());
}

/// The Find button ID of the frame runs `DoFind` only with a window manager; `JumpToWindow` with
/// an unknown window does nothing.
#[test]
fn jump_to_unknown_window_is_ignored() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let spy = WinProcSpy::new(false);
    let _fw = frame_with(&main, spy.clone());
    spy.update_tree();
    let stranger = frame_with(&main, Rc::new(DummyProc));
    let tree_w = spy.tree().unwrap();
    let tv = av_win::controls::tree_view::as_tree_view(&*tree_w).unwrap();
    spy.jump_to_window(&stranger);
    assert!(tv.get_selection() <= 0 || tv.get_node_user_data(tv.get_selection()) as u64 != stranger.win().handle());
}

#[test]
fn interface_names() {
    let _t = Teardown;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let g = frame_with(&main, Rc::new(DummyProc));
    assert_eq!(WinProcSpy::get_interface_from_igz_win(&g), "Gen");
    let f = WinSpyFinder::new();
    let fw: WinRef = f;
    assert_eq!(WinProcSpy::get_interface_from_igz_win(&fw), "unknown");
}

/// WinProcSpy's constructor keeps the modal flag; its Init message is the only one it answers.
#[test]
fn proc_spy_basics() {
    let p = WinProcSpy::new(true);
    assert!(p.is_modal());
    assert!(!WinProcSpy::new(false).is_modal());
    assert!(p.window().is_none());
    assert!(p.query_interface(av_win::ids::IID_IGZWINPROC));
}

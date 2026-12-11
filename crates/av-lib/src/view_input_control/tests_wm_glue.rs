//! Wires the input control to the window manager. Init takes its cursor from the window manager's cursor manager, looked up by ID, and applies it to the window with the flag set to true.
//! `SetCursor` returns early when the requested cursor ID matches the current `mCursor`, so repeated calls with the same ID change nothing.
//! Capture set, release and query are forwarded to the window's `SetCapture`, `ReleaseCapture` and `GetCapture` equivalents.
use super::*;

#[test]
fn init_cursor_and_capture_reach_the_gzwin_wm() {
    let (wm, _gs) = av_win::testing::setup(64, 64);
    let cm = wm.get_cursor_manager().expect("cursor manager of the test WM");
    let gz7 = cm.add_cursor(7);
    let win: Rc<dyn WinInterface> = av_win::mgr::new_window();
    let c = ViewInputControl::new();
    c.cursor_id.set(7);
    c.set_window(Some(&win));
    assert!(c.init());
    let cur = c.get_cursor().expect("+0x18 after Init");
    assert!(Rc::ptr_eq(&WmCursor::from_interface(&*cur).unwrap(), &gz7));
    let on_win = win.win().cursor_ref().expect("window cursor (+0x2a8)");
    assert!(Rc::ptr_eq(&on_win, &gz7));
    assert!(Rc::ptr_eq(c.wm.borrow().as_ref().unwrap(), &wm));

    ViewInputControlInterface::set_cursor_by_id(&c, 7);
    let again = c.get_cursor().unwrap();
    assert_eq!(Rc::as_ptr(&again).cast::<u8>(), Rc::as_ptr(&cur).cast::<u8>());
    ViewInputControlInterface::set_cursor_by_id(&c, 99);
    assert_eq!(c.cursor_id.get(), 7, "unknown ID: nothing");

    assert!(!c.am_capturing());
    assert!(c.set_capture());
    assert!(c.am_capturing());
    assert!(c.release_capture());
    assert!(!c.am_capturing());

    assert!(c.shutdown());
    assert!(c.wm.borrow().is_none() && c.get_cursor().is_none());
    c.set_window(None);
}

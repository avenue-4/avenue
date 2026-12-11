//! The close path of the options dialogs, exercised through the window manager's modal loop: Cancel and Accept run inside the click handler of the pump, post `WinMsgPost(15, window, 1)` (message type 15 becomes the private event 1792, which only the modal loop reads) and call `DestroyWindow`. The loop must return and the window must be gone.
//! While the dialog is modal, a click outside it (the toolbar's options menu) is dropped if a modal window is active and the routing flag is clear, so a second options dialog cannot open over the first.
//! Owner report (city view, 2026-12-01 09:59): the options dialogs "stacked" and did not close, and the Quit tooltip never hid. The window manager was not the cause (these tests pass against it). The frame path's hole-row probe (90cf6dfaa) left closed windows' pixels in the GUI layer over the 3D, so the dialogs and tooltip stayed on screen and clicks fell through to the toolbar. Fixed in 0ba5f9b28 (`avenue::platform::frame::hole_rows_to_clear`, now `hole_rects_to_clear`).

use std::cell::Cell;
use std::rc::Rc;

use av_win::flags::*;
use av_win::message::msg;
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};

/// A dialog whose left click does what `EndDialog` does after Cancel / Accept.
struct Dialog {
    win: Window,
    clicks: Cell<u32>,
}

impl WinInterface for Dialog {
    av_win::impl_win_plumbing!(win);

    fn on_mouse_down_l(&self, _x: i32, _y: i32, _f: u32) -> bool {
        self.clicks.set(self.clicks.get() + 1);
        // EndDialog: only when the window is modal (flag 0x1000) it posts the end of the modal, then it
        // destroys the window through its manager.
        if let Some(wm) = self.get_window_manager() {
            if self.get_flag(MODAL) {
                wm.win_msg_post(msg::END_MODAL, self.win().handle(), 1);
            }
            if let Some(me) = self.win().this() {
                wm.destroy_window(&me);
            }
        }
        true
    }
}

/// The toolbar button that opens an options dialog: counts the clicks that reach it.
struct MenuButton {
    win: Window,
    clicks: Cell<u32>,
}

impl WinInterface for MenuButton {
    av_win::impl_win_plumbing!(win);

    fn on_mouse_down_l(&self, _x: i32, _y: i32, _f: u32) -> bool {
        self.clicks.set(self.clicks.get() + 1);
        true
    }
}

fn setup() -> (Rc<WindowManager>, WinRef, Rc<WinEventQueue>) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    (wm, main, canvas)
}

fn click(canvas: &WinEventQueue, x: i32, y: i32) {
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0, wheel: 0 });
}

#[test]
fn cancel_click_ends_the_modal_and_removes_the_dialog_from_its_parent() {
    let (wm, main, canvas) = setup();
    let _fw = testing::framework_with_idle(&wm, &canvas, || {});
    let dlg = finish_new(Dialog { win: Window::new(), clicks: Cell::new(0) });
    dlg.set_area(200, 200, 300, 300);
    let dlg_ref: WinRef = dlg.clone();
    // The click on the dialog (Cancel) is read by the modal loop's own pump.
    click(&canvas, 210, 210);
    let r = wm.do_modal_win(&dlg_ref);
    assert_eq!(r, 1, "EndDialog's GZWinMsgPost(15, window, 1) ends the loop with 1");
    assert_eq!(dlg.clicks.get(), 1);
    assert!(dlg.get_parent_win().is_none(), "the dialog is no longer a child of the main window");
    assert!(!main.child_exists(&dlg_ref));
    assert!(!dlg.is_visible(), "ChildDeleteAbsolute's Shutdown hid it");
    assert!(!dlg.get_flag(MODAL));
    assert!(!wm.is_modal());
    assert!(wm.get_modal_win().is_none());
    // The valid-window list keeps a window until its destructor removes it, and the test still holds two references. Once they go, nothing in the manager (modal, focus, mouse window, condemned list) keeps the dialog alive.
    let h = dlg_ref.win().handle();
    let weak = Rc::downgrade(&dlg_ref);
    drop(dlg_ref);
    drop(dlg);
    assert!(weak.upgrade().is_none(), "the manager holds no reference to the closed dialog");
    assert!(wm.window_from_handle(h).is_none(), "~cGZWin dropped the dialog from the valid list");
}

#[test]
fn click_outside_the_modal_dialog_does_not_reach_the_toolbar_button() {
    let (wm, main, canvas) = setup();
    let _fw = testing::framework_with_idle(&wm, &canvas, || {});
    let button = finish_new(MenuButton { win: Window::new(), clicks: Cell::new(0) });
    button.set_area(0, 500, 100, 550);
    let button_ref: WinRef = button.clone();
    assert!(main.child_add(&button_ref));
    let dlg = finish_new(Dialog { win: Window::new(), clicks: Cell::new(0) });
    dlg.set_area(200, 200, 300, 300);
    let dlg_ref: WinRef = dlg.clone();
    // First a click on the toolbar button (outside the modal: dropped, the modal flag clear), then
    // Cancel.
    click(&canvas, 10, 510);
    click(&canvas, 210, 210);
    let r = wm.do_modal_win(&dlg_ref);
    assert_eq!(r, 1);
    assert_eq!(button.clicks.get(), 0, "a second options dialog cannot be opened while the first is modal");
    assert_eq!(dlg.clicks.get(), 1);
    // Once the dialog is gone the button works again.
    click(&canvas, 10, 510);
    canvas.pump_turn();
    assert_eq!(button.clicks.get(), 1);
}

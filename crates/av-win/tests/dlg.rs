//! Covers the dialog window's interface query, key-equivalent handling (focus and key-down are passed on to the child), key-up and character events being swallowed, and ending a modal loop.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::dlg::{self, WinDlg, WinDlgInterface};
use av_win::ids;
use av_win::message::{Message, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

/// A dialog under `parent` with two buttons-to-be: "ok" (Return) and
/// "cancel" (Control+Escape).
fn dialog(parent: &WinRef, log: &Log) -> (Rc<WinDlg>, Rc<Rec>, Rc<Rec>) {
    let d = dlg::new_dlg();
    d.set_area(100, 100, 300, 200);
    assert!(parent.child_add(&as_ref(&d)));
    let ok = Rec::new("ok", log);
    ok.set_area(10, 10, 60, 30);
    ok.set_key_equivalent(ok.make_key_equivalent(vk::RETURN, 0));
    let cancel = Rec::new("cancel", log);
    cancel.set_area(70, 10, 120, 30);
    cancel.set_key_equivalent(cancel.make_key_equivalent(vk::ESCAPE, 2));
    assert!(d.child_add(&as_ref(&ok)));
    assert!(d.child_add(&as_ref(&cancel)));
    (d, ok, cancel)
}

#[test]
fn query_interface() {
    let _ = setup();
    let d = dlg::new_dlg();
    // The dialog's interface query returns the interface whose ID is 0xC12E57E2.
    assert_eq!(dlg::IID_IGZWINDLG, 0xC12E_57E2);
    assert!(d.query_interface(0xC12E_57E2));
    for iid in [ids::IID_IGZWIN, ids::IID_IGZUNKNOWN, ids::IID_GZWIN_BASE] {
        assert!(d.query_interface(iid));
    }
    assert!(!d.query_interface(ids::IID_IGZWINTEXT));
    assert!(dlg::as_dlg(d.as_win()).is_some());
    assert!(dlg::query_dlg(d.as_win()).is_some());
    // Flags are Window's: the ctor adds nothing.
    assert_eq!(d.win.flags(), av_win::flags::DEFAULT_FLAGS);
}

#[test]
fn key_equivalents_focus_the_child_and_send_it_the_key() {
    let (wm, main) = setup();
    let log = log();
    let (d, ok, cancel) = dialog(&main, &log);
    assert!(d.on_key_down(vk::RETURN, 0));
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&ok)));
    assert!(d.on_key_down(vk::ESCAPE, 2));
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&cancel)));
    assert_eq!(log.borrow().as_slice(), ["ok:keydown(13,0x0)", "cancel:keydown(27,0x2)"]);
    // The modifiers are part of the equivalent.
    assert!(!d.on_key_down(vk::ESCAPE, 0));
    assert!(!d.on_key_down(65, 0));
    // The child's answer is the dialog's.
    ok.key_result.set(false);
    assert!(!d.on_key_down(vk::RETURN, 0));
    // Key ups and characters are swallowed.
    assert!(d.on_key_up(vk::RETURN, 0));
    assert!(d.on_character((b'a').cast_signed()));
    assert_eq!(log.borrow().len(), 3);
}

#[test]
fn keys_reach_the_dialog_through_the_window_manager() {
    let (wm, main) = setup();
    let log = log();
    let (d, ok, _cancel) = dialog(&main, &log);
    wm.set_focus(Some(&as_ref(&d)));
    let mut k = Message::key(msg::KEY_DOWN, vk::RETURN, 0, 1);
    assert!(wm.process_keyboard_message(&mut k));
    assert_eq!(log.borrow().as_slice(), ["ok:keydown(13,0x0)"]);
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&ok)));
}

#[test]
fn end_dialog_posts_end_modal() {
    let (wm, main) = setup();
    let log = log();
    let (d, _ok, _cancel) = dialog(&main, &log);
    // Without a canvas WinMsgPost has nowhere to post.
    assert!(!d.end_dialog(7));
    let (q, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(q.clone()));
    // WinMsgPost(15, this, code): Win32 1792 (WM_USER) as a private event.
    assert!(d.end_dialog(7));
    assert_eq!(q.pop(), Some(CanvasEvent::Private { code: 1792, data1: d.win.handle(), data2: 7 }));
    assert_eq!(q.pop(), None);
}

#[test]
fn end_dialog_ends_the_modal_loop_with_its_code() {
    let (wm, _main) = setup();
    let (q, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(q.clone()));
    let log = log();
    let d = dlg::new_dlg();
    d.set_area(0, 0, 200, 100);
    let ok = Rec::new("ok", &log);
    ok.set_key_equivalent(ok.make_key_equivalent(vk::RETURN, 0));
    assert!(d.child_add(&as_ref(&ok)));
    // A Return in the loop goes (focus = the dialog) to "ok"; the first idle
    // ends the dialog.
    q.push(CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::RETURN, key_flags: 0, repeat: 1 });
    let d2 = d.clone();
    let done = Rc::new(Cell::new(false));
    let done2 = done.clone();
    testing::framework_with_idle(&wm, &q, move || {
        if !done2.get() {
            done2.set(true);
            d2.end_dialog(42);
        }
    });
    let w: WinRef = d.clone();
    assert_eq!(wm.do_modal_win(&w), 42);
    assert!(done.get());
    assert_eq!(log.borrow().as_slice(), ["ok:keydown(13,0x0)"]);
    // DoModalWin added the parentless dialog and removes it again.
    assert!(d.get_parent_win().is_none());
}

/// A class derived from WinDlg (like WinMsgBox) overriding `EndDialog`.
struct MyDlg {
    win: Window,
    ended: RefCell<Vec<u64>>,
}

impl WinInterface for MyDlg {
    av_win::win_interface_ids! { MyDlg { dyn av_win::controls::dlg::WinDlgInterface } }
    fn as_dlg_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn av_win::controls::dlg::WinDlgInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        dlg::on_key_down(self, key, flags)
    }
}

impl WinDlgInterface for MyDlg {
    fn end_dialog(&self, code: u64) -> bool {
        self.ended.borrow_mut().push(code);
        dlg::end_dialog(self, code)
    }
}

#[test]
fn derived_dialogs_through_query_dlg() {
    let (_wm, main) = setup();
    let m = finish_new(MyDlg { win: Window::new(), ended: RefCell::new(Vec::new()) });
    let w: WinRef = m.clone();
    assert!(main.child_add(&w));
    assert!(dlg::as_dlg(w.as_win()).is_none());
    let i = dlg::query_dlg(w.as_win()).expect("registered");
    i.end_dialog(5);
    assert_eq!(m.ended.borrow().as_slice(), [5]);
}

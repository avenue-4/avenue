//! The HTML control (COM class 0xaa12e5f5) is created through `win_advice_list::gzcom_create_html_win`, av_win's registered HTML window class, since this crate has no separate port of it.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::PersistResourceKey;
use av_win::controls::r#gen as wgen;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;

use crate::win_advice_list::{CLSID_GZ_WIN_HTML, HTMLWin, IID_IGZ_WIN_HTML, gzcom_create_html_win};

/// Interface ID of the window-procedure interface, matched by `query_interface`.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Message type of a control notification.
pub const MSG_CONTROL_NOTIFY: u32 = 3;
/// Notification code of a button click (`cmpq $0x287259f6, 0x8`).
pub const NOTIFY_BUTTON_CLICK: u64 = 0x2872_59f6;
/// The close button's window ID, compared as a full 32-bit value.
pub const ID_CLOSE_BUTTON: u32 = 0xea59_207d;
/// Window flag that marks a modal window (bit 0x1000).
pub const FLAG_MODAL: u32 = 0x1000;
/// `END_MODAL`, posted to the window manager.
pub const MSG_END_MODAL: u32 = 15;
/// Group of the UI scripts: type 0, with group high bits 0x96a006b0.
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// Interface ID of the window generator, requested when a window is created from a script.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// The only credits window entry, as (type 0, script instance, window ID). `show_dialog` rejects any other type.
pub const CREDITS_WINDOW_INFO: (u32, u32, u32) = (0, 0xca55_1016, 0x0a59_2004);
/// ID of the placeholder child that the HTML control replaces.
pub const ID_CREDITS_FRAME: u32 = 0x0a5d_0e13;
/// The placeholder's caption is set to the credits text key (0x8a4924f3, 0x4a5d648f, true).
pub const CREDITS_TEXT_GROUP: u32 = 0x8a49_24f3;
pub const CREDITS_TEXT_INSTANCE: u32 = 0x4a5d_648f;
/// Text sizes the credits HTML can use, in ascending order.
pub const CREDITS_HTML_SIZE_TABLE: [u32; 7] = [8, 10, 12, 16, 19, 24, 48];

/// Holds a reference count, the dialog, and the HTML control. The dialog is kept as its window and asked for the window generator interface when needed, since window creation from a script returns a `WinRef` here.
pub struct CreditsWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<i32>,
    pub dialog: RefCell<Option<WinRef>>,
    /// An HTML window.
    pub html: RefCell<Option<Rc<dyn HTMLWin>>>,
}

impl CreditsWinProc {
    /// Creates the window procedure with all fields empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            dialog: RefCell::new(None),
            html: RefCell::new(None),
        })
    }
    /// Reports success only for the window-procedure interface ID.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> i32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. Reaching zero is left to the owning `Rc` rather than a separate final-release call.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get().wrapping_sub(1).max(0);
        self.ref_count.set(n);
        n
    }
    /// Destroys the object; the destructor runs when the last `Rc` is dropped.
    pub fn final_release(self: Rc<Self>) {
        drop(self);
    }

    /// Ends the dialog if there is one. A modal window first gets an end-modal message (15, window, 1) posted to its window manager, then is destroyed. The dialog and the HTML control are released. A temporary extra reference guards the whole operation.
    pub fn end_dialog(&self) -> i32 {
        let _keep = self.me.upgrade();
        self.add_ref();
        let dlg = self.dialog.borrow().clone();
        if let Some(w) = dlg {
            if let Some(wm) = w.get_window_manager() {
                if w.get_flag(FLAG_MODAL) {
                    wm.win_msg_post(MSG_END_MODAL, w.win().handle(), 1);
                }
                wm.destroy_window(&w);
            }
            let old = self.dialog.borrow_mut().take();
            drop(old);
        }
        let old = self.html.borrow_mut().take();
        drop(old);
        self.release()
    }

    /// Runs the dialog modally. Pauses the simulation and clock (auto game pause with 0, 0, 1, 1), restores the saved window position, runs the window manager's modal loop, then saves the position again. Always returns true.
    /// The dialog field is used without a null check.
    pub fn do_modal_win(&self) -> bool {
        let _pause = ::av_lib::utility::GameAutoPause::new(false, false, true, true);
        let w = self.dialog.borrow().clone().expect("cSC4CreditsWinProc without dialog");
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        true
    }
    /// Shows the credits dialog; only type 0 is accepted (see `CREDITS_WINDOW_INFO`). Drops any previous dialog, creates the script window with no parent, and returns false if that fails. Then runs `init_dialog` and makes this procedure the dialog's window procedure. Returns true.
    pub fn show_dialog(&self, ty: u32) -> bool {
        if ty != 0 {
            return false;
        }
        let (_, instance, win_id) = CREDITS_WINDOW_INFO;
        let key = PersistResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: instance };
        let old = self.dialog.borrow_mut().take();
        drop(old);
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        // Creates the window from its script with no parent, requesting the window generator interface through a query.
        let Some(w) = ::av_lib::utility::create_window_from_script_key(&key, None, win_id, &svc) else { return false };
        if wgen::as_win_gen(&*w).is_none() {
            return false;
        }
        *self.dialog.borrow_mut() = Some(w.clone());
        self.init_dialog();
        let g = wgen::as_win_gen(&*w).expect("cIGZWinGen");
        g.set_win_proc(self.me.upgrade().map(|me| me as Rc<dyn WinProcInterface>));
        true
    }
    /// Finds the placeholder child (ID 0xa5d0e13) and its parent, searching children recursively. Does nothing if either is missing or if the HTML control already exists.
    /// Creates the HTML control in the dialog's HTML slot; stops there if creation fails.
    /// Keeps the placeholder's area, sets its caption to the credits text key (0x8a4924f3, 0x4a5d648f, true), and reads that caption back as a string.
    /// Then fetches the parent's fill colour (result unused), applies the credits text size table, gives the HTML window the placeholder's area and fill colour (200, 220, 220), clears flags 64 and 4, sets flag 8, makes the parent adopt the HTML window as a child, sets its document to the text with an empty base, and deletes the placeholder.
    /// The dialog field is used without a null check.
    pub fn init_dialog(&self) {
        self.init_dialog_with(&gzcom_create_html_win);
    }

    /// Same as [`CreditsWinProc::init_dialog`], but the HTML control is created by the `create_html` callback (called with class 0xaa12e5f5 and interface 0x4a11fd4a) instead of a COM lookup, so tests can record the call.
    pub fn init_dialog_with(&self, create_html: &dyn Fn(u32, u32) -> Option<Rc<dyn HTMLWin>>) {
        let d = self.dialog.borrow().clone().expect("cSC4CreditsWinProc without dialog");
        // The parent is read from the child before the child is checked for null, so a missing placeholder panics here.
        let child = d
            .get_child_window_from_id_recursive(ID_CREDITS_FRAME)
            .expect("cSC4CreditsWinProc::InitDialog: no child 0xa5d0e13 (the original dereferences null)");
        let Some(parent) = child.get_parent_win() else { return };
        if self.html.borrow().is_some() {
            return;
        }
        // Drop the old `html` value (always empty here), then create a new HTML window into it.
        let old = self.html.borrow_mut().take();
        drop(old);
        let Some(html) = create_html(CLSID_GZ_WIN_HTML, IID_IGZ_WIN_HTML) else { return };
        *self.html.borrow_mut() = Some(html.clone());
        let area = child.get_area();
        let caption = ::av_lib::sl_string::SLString::from_ids(CREDITS_TEXT_GROUP, CREDITS_TEXT_INSTANCE, true);
        child.set_caption(caption.string.as_str());
        drop(caption);
        let text = child.get_caption();
        let _ = parent.get_fill_color_native();
        html.set_text_size_table(&CREDITS_HTML_SIZE_TABLE);
        let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
        hw.set_area_rect(&area);
        let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
        hw.set_fill_color_rgb3(200, 220, 220);
        html.set_style(64);
        html.set_style(4);
        html.set_flag(8);
        let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
        parent.child_add(&hw);
        html.set_html(text.as_bytes(), &av_iface::EngineString::new(), 0);
        parent.child_delete(&child);
    }
}

/// Releases the HTML control and the dialog.
impl Drop for CreditsWinProc {
    fn drop(&mut self) {}
}

impl WinProcInterface for CreditsWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        CreditsWinProc::query_interface(self, iid)
    }
    /// Handles messages for the dialog's own window, only while it is visible and only for control notifications (type 3). A click on the close button ends the dialog. Returns true for every notification that gets this far.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        // The original makes this call without checking first.
        let d = self.dialog.borrow().clone().expect("cSC4CreditsWinProc without dialog");
        let same = d.win().handle() == win.win().handle();
        if !same {
            return false;
        }
        if !win.is_visible() || msg.msg_type != MSG_CONTROL_NOTIFY {
            return false;
        }
        if msg.p1 != NOTIFY_BUTTON_CLICK || msg.p2.trunc::<u32>() != ID_CLOSE_BUTTON {
            return true;
        }
        self.end_dialog();
        true
    }
}

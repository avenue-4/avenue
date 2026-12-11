//! The dialog runs through the real av_win (`WM()` is the concrete `WindowManager`), so `DoDialog` and `DoMessage` are not unit-tested here; the window calls each one makes are listed in its doc comment.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_win::controls::r#gen::as_win_gen;
use av_win::controls::opt_grp::{WinOptGrpInterface, as_opt_grp};
use av_win::win::{WinMessageFilter, handle_of};
use av_win::{Message, WinRef};

use av_api::prelude::*;
use persist::ResourceKey;

/// The `WinMessageFilter` interface ID.
pub const IID_IGZWINMESSAGEFILTER: u32 = 0xc6ae_7085;
/// IID of the `WinGenInterface` interface.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// IID of the `WinOptGrpInterface` interface.
pub const IID_IGZWINOPTGRP: u32 = 0xa133_6cc0;
/// Group of the UI scripts (type 0, group `0x96a006b0`).
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// Instance of the dialog's script.
pub const SCRIPT_INSTANCE: u32 = 0x6918_9a5f;
/// ID of the dialog window, which `DoMessage` matches against.
pub const WINDOW_ID: u32 = 0x1000_0001;
/// ID of the option group.
pub const OPT_GRP_ID: u32 = 0x10;
/// Button message: type 3, with p1 `0x287259f6`.
pub const MSG_BUTTON: u32 = 3;
pub const MSG_BUTTON_P1: u64 = 0x2872_59f6;
/// `WinMsgPost` type that ends the modal loop.
pub const MSG_END_MODAL: u32 = 15;
/// The OK button / modal result.
pub const ID_OK: u64 = 11;

/// The terrain change dialog's message filter, holding the dialog value in `value`
/// and the reference count.
pub struct ChangeTerrainUI {
    pub me: Weak<ChangeTerrainUI>,
    /// The value that `DoDialog` edits.
    pub value: Cell<i32>,
    pub ref_count: Cell<i32>,
}

impl ChangeTerrainUI {
    /// Creates the dialog with its reference count and stored value at 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), value: Cell::new(0), ref_count: Cell::new(0) })
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> i32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// When the count is below 2, returns 0 and the owning `Rc` frees the dialog. Otherwise decrements the count.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get();
        if (n.cast_unsigned()) < 2 {
            return 0;
        }
        self.ref_count.set(n - 1);
        n - 1
    }

    /// Returns false if there is no app window. Copies `value` into the stored value, creates the script window {0, `SCRIPT_GROUP`, `SCRIPT_INSTANCE`} under it (ID `WINDOW_ID`; if none, returns false), and registers itself as the message filter.
    /// Clears the av_win generator's window proc, sets option group `OPT_GRP_ID` to 1, then restores the window location via the saver, runs the modal window, and saves the location again.
    /// With result 11 (OK), if the option group's value is 1 the stored value is zeroed, and `value` receives the stored value. Then destroys the window.
    /// Returns whether the result was 11.
    pub fn do_dialog(&self, value: &mut i32) -> bool {
        let Some(parent) = ctx().try_win_sc4_app_win() else { return false };
        self.value.set(*value);
        let key = ResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: SCRIPT_INSTANCE };
        let Some(w) = ::av_lib::utility::create_window_from_script(&key, Some(&parent), WINDOW_ID) else {
            return false;
        };
        let me: Rc<dyn WinMessageFilter> = self.me.upgrade().expect("cSTEChangeTerrainUI");
        w.add_message_filter(me);
        if let Some(g) = as_win_gen(&*w) {
            g.set_win_proc(None);
        }
        if let Some(c) = w.get_child_as(OPT_GRP_ID, IID_IGZWINOPTGRP)
            && let Some(o) = as_opt_grp(&*c)
        {
            o.set_value(1);
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let r = wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        let ok = u64::from(r) == ID_OK;
        if ok {
            if let Some(c) = w.get_child_as(OPT_GRP_ID, IID_IGZWINOPTGRP)
                && let Some(o) = as_opt_grp(&*c)
                && o.get_value() == 1
            {
                self.value.set(0);
            }
            *value = self.value.get();
        }
        wm.destroy_window(&w);
        ok
    }
}

/// The dialog's message handling (`dialog_do_message`, shared shape of the four dialogs):
/// the window's `get_id` must be `window_id` and the message a button press (type 3, p1
/// 0x287259f6), else false. A button in `codes` posts a message (type 15, carrying the window and
/// the button) to the window manager; any button returns true. The original game calls `get_id`
/// without a null check.
pub(crate) fn dialog_do_message(win: Option<&WinRef>, msg: &Message, window_id: u32, codes: &[u64]) -> bool {
    let w = win.expect("cIGZWin");
    if w.get_id() != window_id || msg.msg_type != MSG_BUTTON || msg.p1 != MSG_BUTTON_P1 {
        return false;
    }
    let code = msg.p2;
    let wm = av_win::services::wm().expect("RZ::WM()");
    if codes.contains(&code) {
        wm.win_msg_post(MSG_END_MODAL, handle_of(Some(w)), code);
    }
    true
}

impl WinMessageFilter for ChangeTerrainUI {
    /// Handles messages: for window `WINDOW_ID`, button `ID_OK` posts the end-of-modal message with `ID_OK`.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        dialog_do_message(win, msg, WINDOW_ID, &[ID_OK])
    }
}

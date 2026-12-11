//! GenericDialogWinProc: port of the original game module (sheet R3-O0-02).

use std::cell::Cell;

use av_win::{Message, WinInterface};

/// Button ID that closes the dialog.
pub const K_GENERIC_DIALOG_CLOSE_BUTTON: u64 = 0x2872_59f6;
/// Message type of a control notification.
pub const K_MSG_CONTROL_NOTIFY: u32 = 3;
/// Type posted to the window manager: `END_MODAL`.
pub const K_MSG_END_MODAL: u32 = 15;

/// Reference count for the window procedure.
#[derive(Default)]
pub struct GenericDialogWinProc {
    ref_count: Cell<i32>,
}

impl GenericDialogWinProc {
    pub fn new() -> Self {
        Self::default()
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> i32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. Deletion at zero is left to the owning `Rc` rather than done here.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get().wrapping_sub(1).max(0);
        self.ref_count.set(n);
        n
    }
}

/// Drop does no work beyond the default teardown.
impl Drop for GenericDialogWinProc {
    fn drop(&mut self) {}
}

impl av_win::win::WinProcInterface for GenericDialogWinProc {
    // Queries for the window-proc interface ID (and the value 1) use the trait's default handling.

    /// A control notification (type 3) from the close button posts `END_MODAL` (15) with the window and the message's offset-0x10 field through `WM()`'s `WinMsgPost`, then returns 1. Any other message returns 0.
    /// Does not check the window manager for null; if no manager is present, nothing is posted.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type != K_MSG_CONTROL_NOTIFY || msg.p1 != K_GENERIC_DIALOG_CLOSE_BUTTON {
            return false;
        }
        if let Some(wm) = av_win::services::wm() {
            wm.win_msg_post(K_MSG_END_MODAL, win.win().handle(), msg.p2);
        }
        true
    }
}

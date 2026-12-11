//! Window procedure for the city panel's buttons, which are added by the 3D view window's GUI setup. Each button becomes a command on the command server.

use av_iface::prelude::ctx;
use std::cell::Cell;
#[cfg(test)]
use std::rc::Rc;

use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface};

/// Message 3 with p1 equal to `MSG_BUTTON_P1` is a button press.
pub const MSG_BUTTON_P1: u64 = 678_582_774;

/// Maps each button ID to its command ID.
pub fn panel_command(button: u64) -> Option<u32> {
    match button {
        2_317_198_933 => Some(1_788_042_827),
        3_381_612_360 => Some(1_788_042_809),
        3_390_940_784 => Some(1_788_042_821),
        650_185_278 => Some(1_788_042_812),
        650_185_277 => Some(1_788_042_806),
        _ => None,
    }
}

/// Reports whether the shared 3D view handle is set.
fn view_3d_set() -> bool {
    ctx().try_view3d().is_some()
}

pub struct PanelUIWinProc {
    /// The reference count.
    pub ref_count: Cell<u32>,
}

impl Default for PanelUIWinProc {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelUIWinProc {
    /// Creates a new panel button handler with its reference count at zero.
    pub fn new() -> Self {
        Self { ref_count: Cell::new(0) }
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count. Reaching zero does not destroy the object here; the owner of the `Rc` handles release.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }
}

/// No resources to release on drop.
impl Drop for PanelUIWinProc {
    fn drop(&mut self) {}
}

impl WinProcInterface for PanelUIWinProc {
    /// Recognises interface IDs `1` and `0x22e85d8e`.
    fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == 0x22e8_5d8e
    }

    /// Handles only message 3 with p1 `MSG_BUTTON_P1`, and only while the 3D view is set. The button ID (p2) selects the command, which is sent to the command server as (cmd, 0, 0).
    fn do_win_proc_message(&self, _win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type != 3 || msg.p1 != MSG_BUTTON_P1 || !view_3d_set() {
            return false;
        }
        let Some(cmd) = panel_command(msg.p2) else { return false };
        // Runs the command through the command server's execute call (ExecuteCommand with no extra arguments).
        // The `dyn Any` holds an `Rc<dyn CommandServerExecute>` (av_automata's convention, like win_map_view). No null check is made. The return value of the execute call
        // is not read; returns true.
        let cs = ctx().command_server();
        cs.execute_command_id(cmd);
        true
    }

    /// Only in Avenue (live play, the redraw skip): only button commands are handled, so the paint messages are
    /// left unanswered and the panel paints its default look; there is nothing of its own to hash.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;

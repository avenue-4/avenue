use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Window message announcing that the window procedure is attached (`0xa2bf8ad5`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_WINPROC_ATTACH: u32 = -1564505387i32 as u32;
/// Window message: the window procedure was detached.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_WINPROC_DETACH: u32 = -1564505386i32 as u32;
/// Message2 type the compass listens to (always updates).
pub const MSG_CITY_ROTATION_A: u32 = <msg::CityPostInit as MessageId>::ID;
/// Message2 type the compass listens to (updates when the +4 of void1/void2 differ).
pub const MSG_CITY_ROTATION_B: u32 = <msg::ViewChanged as MessageId>::ID;
/// The messages the compass subscribes to on attach, in order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CityPostInit, msg::ViewChanged];
/// The same messages in the order they are unsubscribed on detach.
const SUBSCRIPTIONS_REVERSED: Subscriptions = subscriptions![msg::ViewChanged, msg::CityPostInit];
/// Interface ID for `MessageTarget2Interface`, served by a separate sub-object.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
/// Interface ID for `WinProcInterface`.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// The window flag the arrows toggle (SetFlag(1, ..): visible).
const FLAG_VISIBLE: u32 = 1;

/// Reads the camera rotation from the renderer's camera control. This is the only use the compass makes of the renderer.
fn camera_rotation() -> Option<i32> {
    Some(ctx().try_renderer()?.get_camera_control()?.get_rotation())
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The compass window procedure. It implements the window procedure interface and a message target
/// interface. It holds the window without taking a reference to it.
/// Its reference count is kept in `ref_count`.
pub struct CompassWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<u32>,
    pub win: RefCell<Option<WinRef>>,
}

impl CompassWinProc {
    /// Creates the compass with a reference count of 0 and no window attached.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), ref_count: Cell::new(0), win: RefCell::new(None) })
    }
    /// Interface ID 1 and `WinProcInterface` return this object. `MessageTarget2Interface` returns the secondary sub-object.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC || iid == IID_IGZMESSAGETARGET2
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. Deletion at zero is left to the owning `Rc` rather than done here.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(n);
        n
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Reads the camera rotation, then walks the child windows with IDs `GetID()+1`, `+2`, and so on, stopping at the first missing ID.
    /// Makes visible only the child whose position matches the rotation. If the rotation is 0, the first child is shown.
    /// Assumes the renderer and window are present; no null checks are made.
    pub fn update_rotation(&self) {
        let Some(mut rot) = camera_rotation() else { return };
        let Some(w) = self.win.borrow().clone() else { return };
        let id = w.get_id();
        let mut next = id.wrapping_add(2);
        let mut child = w.get_child_window_from_id(id.wrapping_add(1));
        while let Some(c) = child {
            c.set_flag(FLAG_VISIBLE, rot == 0);
            child = w.get_child_window_from_id(next);
            rot = rot.wrapping_sub(1);
            next = next.wrapping_add(1);
        }
    }
}

/// No cleanup beyond the base reference-counting state is needed.
impl Drop for CompassWinProc {
    fn drop(&mut self) {}
}

impl WinProcInterface for CompassWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        CompassWinProc::query_interface(self, iid)
    }
    /// On attach, keeps the window and registers for `MSG_CITY_ROTATION_A` then `MSG_CITY_ROTATION_B` with the message service.
    /// On detach, drops the window and unregisters `MSG_CITY_ROTATION_B` then `MSG_CITY_ROTATION_A`.
    /// Returns true for those two messages and false otherwise.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type == MSG_WINPROC_ATTACH {
            *self.win.borrow_mut() = win.win().this();
            if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
            return true;
        }
        if msg.msg_type != MSG_WINPROC_DETACH {
            return false;
        }
        *self.win.borrow_mut() = None;
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
            SUBSCRIPTIONS_REVERSED.remove(&*ms2, &t);
        }
        true
    }
    /// Only in Avenue (live play, the redraw skip): the paint messages are left unanswered, so the compass paints
    /// its default look. The camera rotation reaches the screen only through which rotation child is visible, and
    /// the skip's signature already covers every child's visibility, so there is nothing of its own to hash.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;

impl MessageTarget2Interface for CompassWinProc {
    /// Returns false for other message types.
    /// For `MSG_CITY_ROTATION_B` where data 1 and data 2 hold the same rotation value, nothing changes. Otherwise calls `update_rotation`.
    /// Returns true for both rotation message types.
    /// The rotation value is carried in data 1 and data 2 rather than as pointers, because the message type has no raw pointer slots.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::CityPostInit(_) | msg::ViewChanged(_) => {
                let t = msg.get_type();
                let a = msg.get_data(1).trunc::<i32>();
                let b = msg.get_data(2).trunc::<i32>();
                if t != MSG_CITY_ROTATION_A && a == b {
                    return true;
                }
                self.update_rotation();
                true
            }
            _ => false,
        })
    }
}

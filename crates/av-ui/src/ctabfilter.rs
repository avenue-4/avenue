use std::cell::Cell;

use av_win::win::WinMessageFilter;
use av_win::{Message, WinRef};
use framework::cast::*;

/// The interface ID of the window message filter interface, which is the second ID `query_interface` accepts.
pub const IID_IGZWINMESSAGEFILTER: u32 = 0x22e8_5d8e;
/// Message type code for a character input message.
pub const MSG_CHARACTER: u32 = 4;

/// Holds the reference count, a list, and an int that the constructor zeroes but the class never
/// uses, and the window, which is held with an added reference.
pub struct CtabFilter {
    ref_count: Cell<i32>,
    pub win: Option<WinRef>,
}

impl CtabFilter {
    /// Creates the filter and takes a reference on the window it is given.
    pub fn new(win: Option<WinRef>) -> Self {
        Self { ref_count: Cell::new(0), win }
    }
    /// Returns true for the two supported interface IDs: `1` and `IID_IGZWINMESSAGEFILTER`.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINMESSAGEFILTER
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> i32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. The owning `Rc` frees the value when it reaches zero, not this method.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get().wrapping_sub(1).max(0);
        self.ref_count.set(n);
        n
    }
}

/// Releases the window reference and drops the vector. Both are ordinary fields here, so they are cleaned up automatically.
impl Drop for CtabFilter {
    fn drop(&mut self) {}
}

impl WinMessageFilter for CtabFilter {
    /// Handles a character message whose character (the low byte of the message's character field) is Enter (13) or Tab (9) by forwarding it to the window's message handler. Any other message returns false.
    fn do_message(&self, _win: Option<&WinRef>, msg: &mut Message) -> bool {
        let c = msg.p1.trunc::<i8>();
        if msg.msg_type != MSG_CHARACTER || (c != 13 && c != 9) {
            return false;
        }
        // The original game calls through `win` without checking it.
        let w = self.win.as_ref().expect("cSC4CtabFilter without window");
        w.do_message(msg)
    }
}

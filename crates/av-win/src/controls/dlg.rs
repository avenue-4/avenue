//! The thin dialog base shared by message boxes and other dialogs. It is not registered with the COM director, and its construction does nothing beyond the base window's.
//! A key goes to the child whose key equivalent it is (focused first);
//! characters and key ups are swallowed; `EndDialog` posts the `EndModal` message for the dialog.
//! It holds no fields of its own: it is the base window plus the dialog interface.
//! Derived classes reuse the behaviour through the free functions taking `this: &dyn WinInterface`, implement [`WinDlgInterface`], and register with [`register_dlg_class`] for [`query_dlg`].

use std::rc::Rc;

use crate::message::msg;
use crate::win::{self, WinInterface, Window, base};

/// The dialog interface's IID is the constant below.
pub const IID_IGZWINDLG: u32 = 3_241_039_842; // -1053927454 as a signed value

/// The dialog window interface; the same function is also available from
/// the main window table.
pub trait WinDlgInterface: WinInterface {
    /// Ends the dialog with the given code.
    fn end_dialog(&self, code: u64) -> bool {
        end_dialog(self.as_win(), code)
    }
}
framework::interface_id!(dyn WinDlgInterface = IID_IGZWINDLG);

/// Answers whether `iid` is the dialog interface's IID or one of the base window's, using the IID table of the [`win_interface_ids!`](crate::win_interface_ids) list. Derived classes whose query chains to this one rely on it.
pub fn query_interface(iid: u32) -> bool {
    <WinDlg as crate::win::WinInterface>::class_interface_ids().contains(&iid)
}

/// Finds the child whose key equivalent matches `key` (via `IsChildKeyEquivalent`), focuses it through the window manager's `SetFocus`, and sends it a key-down message (`SendMsg(child, 5, key, flags, 0)`). Returns false if no child matches.
pub fn on_key_down(this: &dyn WinInterface, key: u32, flags: u32) -> bool {
    let Some(child) = this.is_child_key_equivalent(key, flags) else { return false };
    if let Some(wm) = this.get_window_manager() {
        wm.set_focus(Some(&child));
    }
    this.send_msg5(&child, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0)
}

/// Returns true, swallowing the key up.
pub fn on_key_up(_this: &dyn WinInterface, _key: u32, _flags: u32) -> bool {
    true
}

/// Returns true, swallowing the character.
pub fn on_character(_this: &dyn WinInterface, _ch: i8) -> bool {
    true
}

/// `EndDialog(code)` posts the `EndModal` message (message 15) for this window via the window manager's `WinMsgPost`, which ends the modal loop running for this window with `code`.
pub fn end_dialog(this: &dyn WinInterface, code: u64) -> bool {
    match this.get_window_manager() {
        Some(wm) => wm.win_msg_post(msg::END_MODAL, this.win().handle(), code),
        None => false,
    }
}

/// WinDlg.
pub struct WinDlg {
    pub win: Window,
}

impl WinDlg {
    /// The inlined WinDlg ctor: Window's, nothing else.
    pub fn new() -> WinDlg {
        WinDlg { win: Window::new() }
    }
}

impl Default for WinDlg {
    fn default() -> Self {
        Self::new()
    }
}

/// `new WinDlg` as a derived class's ctor runs it.
pub fn new_dlg() -> Rc<WinDlg> {
    win::finish_new(WinDlg::new())
}

impl WinInterface for WinDlg {
    // The interface lookup in its compare order (tools/sc4skel.py WinDlg --faces), then Window's.
    crate::win_interface_ids! { WinDlg { dyn WinDlgInterface } }
    fn as_dlg_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinDlgInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Dlg(self))
    }
    crate::impl_win_plumbing!(win);

    fn on_character(&self, ch: i8) -> bool {
        on_character(self, ch)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        on_key_up(self, key, flags)
    }
    /// Only in Avenue (live play): a dialog paints nothing of its own, so its paint is pure.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

impl WinDlgInterface for WinDlg {}

impl Drop for WinDlg {
    /// Shuts the base window down explicitly before its own teardown runs.
    fn drop(&mut self) {
        base::shutdown(self);
    }
}

/// The interface lookup (-1053927454) as the interface: WinDlg or a derived class that declares the
/// face ([`win_interface_ids!`](crate::win_interface_ids)).
pub fn query_dlg(w: &dyn WinInterface) -> Option<Rc<dyn WinDlgInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_dlg_win())
}

/// The concrete [`WinDlg`] behind a window, when the window is one.
pub fn as_dlg(w: &dyn WinInterface) -> Option<&WinDlg> {
    crate::win_class_as!(w, Dlg)
}

/// WinDlg is not registered with WinCOMDirector: no class factory.
pub fn register() {}

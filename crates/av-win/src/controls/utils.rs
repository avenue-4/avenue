//! Helpers for finding and updating a window's descendants by ID. The recursive lookups also match the window itself against its own ID.
//! `set_edit_text` and `set_spinner_value` reach the text-edit and spinner controls, which live in other modules, through an interface lookup and a single method call behind [`WinTextEditSetText`] / [`WinSpinnerSetValue`]. The owning module registers the cast with [`register_text_edit`] / [`register_spinner`].

use crate::controls::btn::{self, WinBtnInterface};
use crate::flags::*;
use crate::ids;
use crate::win::{WinInterface, WinRef};

/// The text edit control's `SetText` slot, which `SetEditText` calls.
/// Sets the edit control's text from a string, with a flag controlling whether it notifies
/// listeners.
pub trait WinTextEditSetText {
    fn set_text(&self, text: &str, notify: bool) -> bool;
}

/// The spinner's `SetValue` slot, which `SetSpinnerValue` calls.
/// Sets the spinner's value to an integer.
pub trait WinSpinnerSetValue {
    fn set_value(&self, value: i32) -> bool;
}

/// Delegates to the parent window's `GetChildAs` to find a child with the given ID and interface. The parent is not checked for existence, so a window without one has nothing to search.
pub fn find_sibling_as(win: &dyn WinInterface, id: u32, iid: u32) -> Option<WinRef> {
    let parent = win.get_parent_win()?;
    parent.get_child_as(id, iid)
}

/// Returns false if no window has the ID. If the visibility differs from `show`, sets the visibility flag to `show` and, when `invalidate` is set, invalidates the window and its parents. Returns true whenever the window exists.
pub fn set_window_visible(win: &dyn WinInterface, id: u32, show: bool, invalidate: bool) -> bool {
    let Some(w) = win.get_child_window_from_id_recursive(id) else { return false };
    if w.get_flag(VISIBLE) != show {
        w.set_flag(VISIBLE, show);
        if invalidate {
            w.invalidate_self_and_parents();
        }
    }
    true
}

/// Returns the window's visibility flag, or false if no window has the ID.
pub fn get_window_visible(win: &dyn WinInterface, id: u32) -> bool {
    match win.get_child_window_from_id_recursive(id) {
        Some(w) => w.get_flag(VISIBLE),
        None => false,
    }
}

/// Sets the window's enabled flag (flag 2) to `on`. Returns false if no window has the ID.
pub fn set_window_enabled(win: &dyn WinInterface, id: u32, on: bool) -> bool {
    let Some(w) = win.get_child_window_from_id_recursive(id) else { return false };
    w.set_flag(ENABLED, on);
    true
}

/// Sets the caption of the window with the ID and returns the result of the caption setter. Returns false if no window has that ID.
pub fn set_window_caption(win: &dyn WinInterface, id: u32, caption: &str) -> bool {
    let Some(w) = win.get_child_window_from_id_recursive(id) else { return false };
    w.set_caption(caption);
    true
}

/// Sets the notification target of the window with the ID. Returns false if no window has that ID.
pub fn set_window_notification_target(win: &dyn WinInterface, id: u32, target: Option<&WinRef>) -> bool {
    let Some(w) = win.get_child_window_from_id_recursive(id) else { return false };
    w.set_notification_target(target);
    true
}

/// Child-enumeration callback: sets the child's notification target, then applies the same target to all of its descendants. Always returns true.
fn s_set_notification(child: &WinRef, target: Option<&WinRef>) -> bool {
    child.set_notification_target(target);
    child.enum_children(ids::IID_IGZWIN, &mut |_, _, c| s_set_notification(c, target));
    true
}

/// Sets the notification target on every descendant of `win`, not `win` itself. Returns the result of enumerating the children, which is false when there are none.
pub fn set_window_notification_target_recursive(win: &dyn WinInterface, target: Option<&WinRef>) -> bool {
    win.enum_children(ids::IID_IGZWIN, &mut |_, _, c| s_set_notification(c, target))
}

/// Sets the notification target on every descendant of the window with the ID, not that window itself. Returns false if no window has the ID.
pub fn set_window_notification_target_recursive_id(win: &dyn WinInterface, id: u32, target: Option<&WinRef>) -> bool {
    let Some(w) = win.get_child_window_from_id_recursive(id) else { return false };
    w.enum_children(ids::IID_IGZWIN, &mut |_, _, c| s_set_notification(c, target));
    true
}

/// Finds the button with the ID (searching recursively) and turns it on or off. Returns false if there is no such button.
pub fn set_button_toggle_state(win: &dyn WinInterface, id: u32, on: bool) -> bool {
    let Some(w) = win.get_child_as_recursive(id, ids::IID_IGZWINBTN) else { return false };
    let Some(b) = btn::as_btn(&*w) else { return false };
    if on {
        b.toggle_on();
    } else {
        b.toggle_off();
    }
    true
}

/// Returns whether the button with the ID is on. Returns false if there is no such button.
pub fn get_button_toggle_state(win: &dyn WinInterface, id: u32) -> bool {
    let Some(w) = win.get_child_as_recursive(id, ids::IID_IGZWINBTN) else { return false };
    match btn::as_btn(&*w) {
        Some(b) => b.is_on(),
        None => false,
    }
}

/// Does nothing if `first + count` does not exceed `first` (unsigned arithmetic, so a wrapping range is ignored). Otherwise, toggles the buttons with IDs `first..first+count` on exactly when their ID equals `selected`.
pub fn exclude_button_by_range(win: &dyn WinInterface, first: u32, count: u32, selected: u32) {
    if first.wrapping_add(count) <= first {
        return;
    }
    let mut id = first;
    let mut n = count;
    loop {
        set_button_toggle_state(win, id, selected == id);
        id = id.wrapping_add(1);
        n = n.wrapping_sub(1);
        if n == 0 {
            break;
        }
    }
}

/// Finds the text-edit control with the ID (searching recursively) and sets its text, passing `false` as the second argument. Returns false if there is no such control.
pub fn set_edit_text(win: &dyn WinInterface, id: u32, text: &str) -> bool {
    let Some(w) = win.get_child_as_recursive(id, ids::IID_IGZWINTEXTEDIT) else { return false };
    if let Some(t) = w.text_edit_set_text_face() {
        t.set_text(text, false);
    }
    true
}

/// Finds the spinner with the ID (searching recursively) and sets its value. Returns false if there is no such spinner.
pub fn set_spinner_value(win: &dyn WinInterface, id: u32, value: i32) -> bool {
    let Some(w) = win.get_child_as_recursive(id, ids::IID_IGZWINSPINNER) else { return false };
    if let Some(s) = w.spinner_set_value_face() {
        s.set_value(value);
    }
    true
}

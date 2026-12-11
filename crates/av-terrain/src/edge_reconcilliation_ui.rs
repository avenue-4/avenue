//! Three dialog message filters, each 16 bytes with a reference count at offset 8. Like the terrain change dialogs, they run through the real windowing layer, so `do_dialog` and `do_message` have no unit test here.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::r#gen::as_win_gen;
use av_win::question::{Question, Reply};
use av_win::win::WinMessageFilter;
use av_win::{Message, WinRef};

use crate::change_terrain_ui::{SCRIPT_GROUP, dialog_do_message};
use av_api::prelude::*;
use persist::ResourceKey;

/// ID shared by the three dialog windows.
pub const WINDOW_ID: u32 = 0x6a4d_0a59;
/// The OK button / the modal result `DoDialog` tests (`cmpl $0x6a4d0a6b`).
pub const ID_OK: u64 = 0x6a4d_0a6b;
/// The second button of the Mismatch and Damage dialogs.
pub const ID_OTHER: u64 = 0x6a4d_0a71;
/// Script instances (`movl $...` into the key at -0x40/-0x38).
pub const MISMATCH_INSTANCE: u32 = 0x8a4d_0a17;
pub const NO_MISMATCH_INSTANCE: u32 = 0x0a4d_0c43;
pub const DAMAGE_INSTANCE: u32 = 0xca4d_0b22;
/// Mismatch's check box (`GetChildAsRecursive` id) and WinBtnInterface (iid 34832).
pub const MISMATCH_CHECKBOX_ID: u32 = 0x6a4d_345b;
pub const IID_IGZWINBTN: u32 = 0x8810;
/// `SL::spPreferences` byte Mismatch writes (`v9[1260]`): `!IsChecked()` of the check box.
pub const PREF_EDGE_MISMATCH: usize = 0x4ec;

macro_rules! edge_dialog {
    ($t:ident) => {
        pub struct $t {
            pub me: Weak<$t>,
            pub ref_count: Cell<i32>,
        }

        impl $t {
            /// Creates the dialog filter with a reference count of 0.
            pub fn new() -> Rc<Self> {
                Rc::new_cyclic(|me| Self { me: me.clone(), ref_count: Cell::new(0) })
            }
            /// Increments the reference count and returns it.
            pub fn add_ref(&self) -> i32 {
                let n = self.ref_count.get().wrapping_add(1);
                self.ref_count.set(n);
                n
            }
            /// When the count is below 2, returns 0 and the owning `Rc` frees the filter. Otherwise decrements the count.
            pub fn release(&self) -> i32 {
                let n = self.ref_count.get();
                if n.cast_unsigned() < 2 {
                    return 0;
                }
                self.ref_count.set(n - 1);
                n - 1
            }
            fn filter(&self) -> Rc<dyn WinMessageFilter> {
                self.me.upgrade().expect(stringify!($t))
            }
        }
    };
}

edge_dialog!(STEEdgeReconcileInformMismatch);
edge_dialog!(STEEdgeReconcileInformNoMismatch);
edge_dialog!(STEEdgeReconcileInformDamage);

/// The part the three dialog entry points share once the window exists: it adds the message filter,
/// clears the window's win proc, restores the saved window location, runs the window modally, and
/// then saves the window location. Returns the modal result.
fn run_modal(w: &WinRef, filter: Rc<dyn WinMessageFilter>, wm: &av_win::mgr::WindowManager) -> u32 {
    w.add_message_filter(filter);
    if let Some(g) = as_win_gen(&**w) {
        g.set_win_proc(None);
    }
    let saver = ctx().win_location_saver();
    saver.restore_window_location(Some(w), true);
    let r = wm.do_modal_win(w);
    saver.save_window_location(Some(w));
    r
}

// `None`: no app window to parent to; `Some(None)`: the script produced no window.
#[allow(clippy::option_option)]
fn script_window(instance: u32) -> Option<Option<WinRef>> {
    let parent = ctx().try_win_sc4_app_win()?;
    let key = ResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: instance };
    Some(::av_lib::utility::create_window_from_script(&key, Some(&parent), WINDOW_ID))
}

/// The answer to a dialog asked as a question a front end hosts, and the id of the question's check box if it had one.
type HostedAnswer = (Reply, Option<u32>);

/// The dialog of script `instance` asked as a question a front end hosts, in place of its window (none is created):
/// only the `buttons` the dialog's filter ends it with answer it, and Escape gives what the dialog's Escape gives.
/// The focus is kept as around the dialog. `None` without the app window the dialog needs as its parent;
/// `Some(None)` when the script has no such window.
fn ask_hosted(instance: u32, buttons: &[u64]) -> Option<Option<HostedAnswer>> {
    ctx().try_win_sc4_app_win()?;
    let key = ResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: instance };
    let Some(layout) = ::av_lib::utility::describe_window_from_script(&key, WINDOW_ID) else { return Some(None) };
    let mut question = Question::from_layout(&layout);
    question.answers.retain(|a| buttons.contains(&u64::from(a.code)));
    let check = question.check.as_ref().map(|c| c.id);
    let wm = av_win::services::wm().expect("RZ::WM()");
    let focus = wm.get_focus();
    let reply = wm.ask(question);
    if wm.is_window_valid(focus.as_ref()) {
        wm.set_focus(focus.as_ref());
    }
    Some(Some((reply, check)))
}

/// Remembers the mismatch dialog's check box: the preference is the opposite of its state, and a change saves the
/// preferences. Without the check box nothing changes.
fn remember_mismatch_choice(checked: Option<bool>) {
    let prefs = ctx().preferences();
    let old = prefs.bytes()[PREF_EDGE_MISMATCH];
    if let Some(checked) = checked {
        prefs.bytes_mut()[PREF_EDGE_MISMATCH] = u8::from(checked) ^ 1;
    }
    if old != prefs.bytes()[PREF_EDGE_MISMATCH] {
        ctx().sc4().save_preferences();
    }
}

impl STEEdgeReconcileInformMismatch {
    /// Shows the mismatch dialog modally, with the app window as parent, and remembers the current focus window to restore afterwards.
    /// The dialog is built from the script `{0, 0x96a006b0, 0x8a4d0a17}` and has window ID 0x6a4d0a59.
    /// Returns true when the modal run ends with 0x6a4d0a6b.
    /// If the check box 0x6a4d345b is present, the preference at index 0x4ec is set to the opposite of its checked state, and a change saves the preferences.
    /// Afterwards the dialog window is destroyed and, if still valid, focus returns to the previous window. Returns false when there is no parent or window.
    /// While a front end hosts the game's questions, the same dialog is a question and no window is created.
    pub fn do_dialog(&self) -> bool {
        if av_win::question::hosted() {
            let Some(Some((reply, check))) = ask_hosted(MISMATCH_INSTANCE, &[ID_OTHER, ID_OK]) else { return false };
            remember_mismatch_choice((check == Some(MISMATCH_CHECKBOX_ID)).then_some(reply.checked));
            return u64::from(reply.code) == ID_OK;
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let focus = wm.get_focus();
        let Some(Some(w)) = script_window(MISMATCH_INSTANCE) else { return false };
        let ok = u64::from(run_modal(&w, self.filter(), &wm)) == ID_OK;
        let checked = w
            .get_child_as_recursive(MISMATCH_CHECKBOX_ID, IID_IGZWINBTN)
            .and_then(|c| as_btn(&*c).map(|b| b.is_checked()));
        remember_mismatch_choice(checked);
        wm.destroy_window(&w);
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
        ok
    }
}

impl WinMessageFilter for STEEdgeReconcileInformMismatch {
    /// Handles messages for the mismatch dialog window 0x6a4d0a59. Buttons 0x6a4d0a71 and 0x6a4d0a6b end the modal loop with that button's ID.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        dialog_do_message(win, msg, WINDOW_ID, &[ID_OTHER, ID_OK])
    }
}

impl STEEdgeReconcileInformNoMismatch {
    /// Shows the no-mismatch dialog, built from the script `{0, 0x96a006b0, 0x0a4d0c43}`, with no preference handling. Focus is saved and restored as in the mismatch dialog.
    /// Returns true whenever the app window exists, even without a dialog window, and false otherwise.
    /// While a front end hosts the game's questions, the same dialog is a question and no window is created.
    pub fn do_dialog(&self) -> bool {
        if av_win::question::hosted() {
            return ask_hosted(NO_MISMATCH_INSTANCE, &[ID_OK]).is_some();
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let focus = wm.get_focus();
        let Some(w) = script_window(NO_MISMATCH_INSTANCE) else { return false };
        if let Some(w) = w {
            run_modal(&w, self.filter(), &wm);
            wm.destroy_window(&w);
            if wm.is_window_valid(focus.as_ref()) {
                wm.set_focus(focus.as_ref());
            }
        }
        true
    }
}

impl WinMessageFilter for STEEdgeReconcileInformNoMismatch {
    /// Handles messages for window 0x6a4d0a59. Button 0x6a4d0a6b ends the modal loop with that button's ID.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        dialog_do_message(win, msg, WINDOW_ID, &[ID_OK])
    }
}

impl STEEdgeReconcileInformDamage {
    /// Shows the damage dialog, built from the script `{0, 0x96a006b0, 0xca4d0b22}`, with no preference handling. Focus is saved and restored as in the mismatch dialog.
    /// Returns true when the modal run ends with 0x6a4d0a6b.
    /// While a front end hosts the game's questions, the same dialog is a question and no window is created.
    pub fn do_dialog(&self) -> bool {
        if av_win::question::hosted() {
            let answer = ask_hosted(DAMAGE_INSTANCE, &[ID_OTHER, ID_OK]).flatten();
            return answer.is_some_and(|(reply, _)| u64::from(reply.code) == ID_OK);
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let focus = wm.get_focus();
        let Some(Some(w)) = script_window(DAMAGE_INSTANCE) else { return false };
        let ok = u64::from(run_modal(&w, self.filter(), &wm)) == ID_OK;
        wm.destroy_window(&w);
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
        ok
    }
}

impl WinMessageFilter for STEEdgeReconcileInformDamage {
    /// Handles messages for window 0x6a4d0a59. Buttons 0x6a4d0a71 and 0x6a4d0a6b end the modal loop with that button's ID.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        dialog_do_message(win, msg, WINDOW_ID, &[ID_OTHER, ID_OK])
    }
}

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::r#gen::WinGenInterface;
use av_win::controls::text_edit::{WinTextEditInterface, as_text_edit};
use av_win::controls::utils;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;

/// Interface ID for the window-procedure interface (`WinProcInterface`).
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Interface ID for the text-edit window interface (`WinTextEditInterface`).
pub const IID_IGZWINTEXTEDIT: u32 = 588913751;
/// The city name edit.
pub const ID_CITY_NAME: u32 = 2856405439; // -1438561857 as a signed value
/// The mayor name edit.
pub const ID_MAYOR_NAME: u32 = 2856405458; // -1438561838 as a signed value
/// The OK button (enabled only with both names).
pub const ID_OK: u32 = 708920510;
/// The OK command from the keyboard accelerator.
pub const ID_OK_ALT: u32 = 1119339350;
/// Cancel buttons.
pub const ID_CANCEL: u32 = 1119339347;
pub const ID_CANCEL_ALT: u32 = 2319533201; // -1975434095 as a signed value
/// The three difficulty buttons (easy, medium, hard).
pub const ID_DIFFICULTY_FIRST: u32 = 716620659;
/// Message types.
pub const MSG_WINPROC_ATTACH: u32 = 2730461909; // -1564505387 as a signed value
pub const MSG_WINPROC_DETACH: u32 = 2730461910; // -1564505386 as a signed value
pub const MSG_TEXT_CHANGED: u32 = 2601865944; // -1693101352 as a signed value
pub const MSG_SET_FOCUS: u32 = 17;
pub const MSG_CONTROL_NOTIFY: u32 = 3;
pub const MSG_CHARACTER: u32 = 4;
/// Notification code of a button click.
pub const NOTIFY_BUTTON_CLICK: u64 = 0x2872_59f6;
/// Window flags: enabled (2) and modal (0x1000).
const FLAG_ENABLED: u32 = 2;
const FLAG_MODAL: u32 = 0x1000;
/// `END_MODAL`, posted to the window manager.
const MSG_END_MODAL: u32 = 15;

/// The original struct is 0x38 bytes. It holds the reference count (`ref_count`), an unused list,
/// the chosen difficulty (`difficulty`), and the dialog window (`dialog`), which is
/// reference-counted.
pub struct EstablishCityWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<i32>,
    pub difficulty: Cell<i32>,
    pub dialog: RefCell<Option<Rc<dyn WinGenInterface>>>,
}

/// True if any byte of the text is above ASCII space; bytes below 33 are skipped.
fn has_visible_char(s: &str) -> bool {
    s.as_bytes().iter().any(|&b| b >= 33)
}

impl EstablishCityWinProc {
    /// Keeps a reference to the dialog and runs `init_dialog`.
    pub fn new(dialog: Option<Rc<dyn WinGenInterface>>) -> Rc<Self> {
        let me = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            difficulty: Cell::new(0),
            dialog: RefCell::new(dialog),
        });
        me.init_dialog();
        me
    }
    /// Returns true for IID 1 and for the window-procedure interface.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC
    }
    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> i32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. The owning `Rc` frees the object when it reaches zero, not this method.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get().wrapping_sub(1).max(0);
        self.ref_count.set(n);
        n
    }

    /// The dialog's window, obtained with `as_igz_win`. The original never checks whether the
    /// dialog is set here.
    fn win(&self) -> WinRef {
        let d = self.dialog.borrow().clone().expect("cSC4EstablishCityWinProc without dialog");
        d.as_igz_win().expect("AsIGZWin")
    }

    /// Reads the difficulty level from the city, sends it to every descendant window, turns on only the matching difficulty button, then validates the names.
    pub fn init_dialog(&self) -> bool {
        let city = ctx().city();
        self.difficulty.set(city.get_difficulty_level());
        let w = self.win();
        utils::set_window_notification_target_recursive(&*w, Some(&w));
        let sel = (self.difficulty.get().cast_unsigned()).wrapping_add(ID_DIFFICULTY_FIRST);
        utils::exclude_button_by_range(&*w, ID_DIFFICULTY_FIRST, 3, sel);
        self.validate_city_and_mayor_names()
    }

    /// Enables the OK button exactly when both name edits contain a byte above space, and returns that result. If a window is missing, nothing changes and the result is true.
    pub fn validate_city_and_mayor_names(&self) -> bool {
        let w = self.win();
        let Some(city) = w.get_child_as_recursive(ID_CITY_NAME, IID_IGZWINTEXTEDIT) else { return true };
        let Some(mayor) = w.get_child_as_recursive(ID_MAYOR_NAME, IID_IGZWINTEXTEDIT) else { return true };
        let Some(ok) = w.get_child_window_from_id_recursive(ID_OK) else { return true };
        let text = |e: &WinRef| {
            as_text_edit(&**e).map_or_default(av_win::controls::text_edit::WinTextEditInterface::get_text_string)
        };
        if !has_visible_char(&text(&city)) {
            ok.set_flag(FLAG_ENABLED, false);
            return false;
        }
        if !has_visible_char(&text(&mayor)) {
            ok.set_flag(FLAG_ENABLED, false);
            return false;
        }
        ok.set_flag(FLAG_ENABLED, true);
        true
    }

    /// Does nothing without a dialog. Otherwise the dialog drops its window procedure. A modal window gets an end-modal message (id 15) carrying the window and the `ok` flag, posted to its manager. Any other window is removed from its parent. Finally the dialog reference is released. The object is kept alive for the duration of the call.
    pub fn end_dialog(&self, ok: bool) {
        let Some(d) = self.dialog.borrow().clone() else { return };
        let _keep = self.me.upgrade();
        self.add_ref();
        d.set_win_proc(None);
        let w = d.as_igz_win().expect("AsIGZWin");
        let wm = w.get_window_manager();
        if !w.get_flag(FLAG_MODAL) {
            if let Some(p) = w.get_parent_win() {
                p.child_delete(&w);
            }
        } else if let Some(wm) = wm {
            wm.win_msg_post(MSG_END_MODAL, w.win().handle(), u64::from(!ok));
        }
        let old = self.dialog.borrow_mut().take();
        drop(old);
        self.release();
    }

    /// Tab moves focus between the two name edits, selecting all text in the one that gets focus and clearing the selection in the other. Enter ends the dialog when the names are valid. Returns true for both keys and false for other characters.
    pub fn on_character(&self, c: u8) -> bool {
        match c {
            9 => {
                let w = self.win();
                let Some(city) = w.get_child_as_recursive(ID_CITY_NAME, IID_IGZWINTEXTEDIT) else { return true };
                let Some(mayor) = w.get_child_as_recursive(ID_MAYOR_NAME, IID_IGZWINTEXTEDIT) else { return true };
                let wm = av_win::services::wm().expect("RZ::WM()");
                let focus = wm.get_focus().map(|f| f.win().handle());
                let (to, other) = if focus == Some(city.win().handle()) { (&mayor, &city) } else { (&city, &mayor) };
                if let Some(t) = as_text_edit(&**to) {
                    t.set_selection(0, t.get_text_length());
                }
                wm.set_focus(Some(to));
                if let Some(t) = as_text_edit(&**other) {
                    t.set_selection(0, 0);
                }
                true
            }
            13 => {
                if self.validate_city_and_mayor_names() {
                    self.end_dialog(true);
                }
                true
            }
            _ => false,
        }
    }

    /// Handles button clicks only. The message ID is compared as 32 bits. Difficulty buttons set the difficulty and the exclusive toggle. OK ends the dialog when the names are valid. Cancel ends it. Returns true for those button IDs.
    pub fn do_command(&self, msg: &Message) -> bool {
        if msg.p1 != NOTIFY_BUTTON_CLICK {
            return false;
        }
        let id = msg.p2.trunc::<u32>();
        match id {
            716620659..=716620661 => {
                self.difficulty.set((id - ID_DIFFICULTY_FIRST).cast_signed());
                utils::exclude_button_by_range(&*self.win(), ID_DIFFICULTY_FIRST, 3, id);
                true
            }
            ID_OK | ID_OK_ALT => {
                if self.validate_city_and_mayor_names() {
                    self.end_dialog(true);
                }
                true
            }
            ID_CANCEL | ID_CANCEL_ALT => {
                self.end_dialog(false);
                true
            }
            _ => false,
        }
    }

    /// Shuts the dialog down without accepting it.
    pub fn shutdown(&self) -> bool {
        self.end_dialog(false);
        true
    }
}

/// Releases the dialog reference. The remaining fields are dropped automatically.
impl Drop for EstablishCityWinProc {
    fn drop(&mut self) {}
}

impl WinProcInterface for EstablishCityWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        EstablishCityWinProc::query_interface(self, iid)
    }
    /// Only handles messages for the dialog's own window. Attach and detach return true. Text changes re-validate the names and return true. On focus, the city name edit takes focus and the method returns true. Commands and characters are forwarded to `do_command` and `gz_on_character`.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if self.win().win().handle() != win.win().handle() {
            return false;
        }
        match msg.msg_type {
            MSG_WINPROC_ATTACH | MSG_WINPROC_DETACH => true,
            MSG_TEXT_CHANGED => {
                self.validate_city_and_mayor_names();
                true
            }
            MSG_SET_FOCUS => {
                if let Some(e) = self.win().get_child_as_recursive(ID_CITY_NAME, IID_IGZWINTEXTEDIT) {
                    let wm = av_win::services::wm().expect("RZ::WM()");
                    wm.set_focus(Some(&e));
                }
                true
            }
            MSG_CONTROL_NOTIFY => self.do_command(msg),
            MSG_CHARACTER => self.on_character(msg.p1.trunc::<u8>()),
            _ => false,
        }
    }
}

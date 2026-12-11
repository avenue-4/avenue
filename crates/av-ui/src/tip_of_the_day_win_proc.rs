//! Tip-of-the-day dialog window procedure.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::*;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};

/// Interface ID of the `WinProcInterface` interface.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Resource type of the listed exemplars.
pub const EXEMPLAR_TYPE: u32 = 0x6534_284a;
/// Value of the `ExemplarType` property (`0x10`) of a tip.
pub const TIP_EXEMPLAR_TYPE: u32 = 41;
/// Window message IDs matched by the proc: attach, and detach (the ID after it).
pub const MSG_WINPROC_ATTACH: u32 = 0xa2bf_8ad5;
pub const MSG_WINPROC_DETACH: u32 = 0xa2bf_8ad6;
pub const MSG_COMMAND: u32 = 3;
/// Class and IDs of the commands the dialog handles.
pub const COMMAND_CLASS: u32 = 0x2872_59f6;
pub const ID_NEXT: u32 = 0x2a3e_a604;
pub const ID_PREV: u32 = 0x4a3e_a5fd;
pub const ID_CLOSE_A: u32 = 0x42b7_c353;
pub const ID_CLOSE_B: u32 = 0x42b7_c356;
pub const ID_CLOSE_C: u32 = 0xaa3b_e170;

thread_local! {
    /// Whether the tip dialog has been shown already.
    static HAS_BEEN_SHOWN: Cell<bool> = const { Cell::new(false) };
    /// Cached result: whether any tip entries are present.
    static ENTRIES_PRESENT: Cell<bool> = const { Cell::new(false) };
    /// True while the entry check is in progress.
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    /// Whether the entry check has already run.
    static HAVE_CHECKED: Cell<bool> = const { Cell::new(false) };
}

/// Group, instance and ID of the dialog's window script.
pub const DIALOG_GROUP: u32 = 0x96a0_06b0;
pub const DIALOG_INSTANCE: u32 = 0xca3b_dd94;
pub const DIALOG_ID: u32 = 0x4a3b_e152;
/// The child that gives the HTML window's area (`InitDialog`: `movl $0xaa3be17e, %esi`, `GetChildWindowFromID`).
pub const HTML_PLACEHOLDER_ID: u32 = 0xaa3b_e17e;
/// The "show tips" button (`EndDialog`: GetChildAs(0xaa3be181, WinBtnInterface 34832)).
pub const SHOW_TIPS_BUTTON_ID: u32 = 0xaa3b_e181;
/// Offsets in the preferences record: the 'show tips' checkbox byte, and the instance of the last tip shown (at 0x4a0).
pub const PREFS_SHOW_TIPS: usize = 0x49c;
pub const PREFS_LAST_TIP: usize = 0x4a0;
/// Window flag cleared when the dialog is created (bit `0x800`).
pub const DIALOG_CLEARED_FLAG: u32 = 0x800;

/// The HTML window, created through the component manager, by the slots used.
pub use crate::win_advice_list::HTMLWin;
use framework::cast::*;

/// The proc's state: the base window-proc interface, a reference count (`ref_count`),
/// a list of keys (`tips`), an index (`index`), the window (`win`), the HTML window,
/// and a further field that is only released.
pub struct TipOfTheDayWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<u32>,
    /// A list of persistent resource keys.
    pub tips: RefCell<Vec<PersistResourceKey>>,
    pub index: Cell<u32>,
    pub win: RefCell<Option<WinRef>>,
    pub html: RefCell<Option<Rc<dyn HTMLWin>>>,
}

impl TipOfTheDayWinProc {
    /// Creates the object with its reference count at 1 and all other fields zeroed.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(1),
            tips: RefCell::new(Vec::new()),
            index: Cell::new(0),
            win: RefCell::new(None),
            html: RefCell::new(None),
        })
    }
    /// Reports support (1) for the `WinProcInterface` interface.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count; freeing at zero is left to the Rc.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(n);
        n
    }
    pub fn has_been_shown_already() -> bool {
        HAS_BEEN_SHOWN.with(std::cell::Cell::get)
    }
    /// A single scan, without an object, to find out whether any tip exists.
    pub fn entries_present() -> bool {
        if ENTRIES_PRESENT.with(std::cell::Cell::get) {
            return true;
        }
        if HAVE_CHECKED.with(std::cell::Cell::get) {
            return false;
        }
        HAVE_CHECKED.with(|c| c.set(true));
        CHECKING.with(|c| c.set(true));
        Self::load_all_exemplar_data(None);
        CHECKING.with(|c| c.set(false));
        ENTRIES_PRESENT.with(std::cell::Cell::get)
    }
    /// Lists the exemplars of type `0x6534284a` from the resource manager, empties the object's vector, and passes each key to the callback, in the manager's enumeration order.
    pub fn load_all_exemplar_data(this: Option<&Self>) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(keys) = rm.get_available_resource_list_for_type(EXEMPLAR_TYPE) else { return };
        if let Some(t) = this {
            t.tips.borrow_mut().clear();
        }
        for k in &keys {
            Self::load_all_exemplar_data_callback(k, this);
        }
    }
    /// Returns early if an entries check has already found tips. Otherwise loads the exemplar and, if its `ExemplarType` (`0x10`) is 41, marks entries present while checking, or else appends the key to the vector.
    pub fn load_all_exemplar_data_callback(key: &PersistResourceKey, this: Option<&Self>) {
        if CHECKING.with(std::cell::Cell::get) && ENTRIES_PRESENT.with(std::cell::Cell::get) {
            return;
        }
        let Some(rm) = av_iface::prelude::ctx().try_rm() else { return };
        let Some(ex) = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*rm, key) else { return };
        let holder = ex.as_isc_property_holder();
        if property_value_u32(holder.as_deref(), 0x10) != Some(TIP_EXEMPLAR_TYPE) {
            return;
        }
        if CHECKING.with(std::cell::Cell::get) {
            ENTRIES_PRESENT.with(|c| c.set(true));
        } else if let Some(t) = this {
            // The original does not test the pointer (it crashes with null).
            t.tips.borrow_mut().push(*key);
        }
    }
    /// Advances to the next tip (wrapping to the first at the end) or goes back (wrapping to the last from the first), and shows it.
    pub fn go_to_next_tip(&self, forward: bool) {
        let n = self.tips.borrow().len();
        if n == 0 {
            return;
        }
        let cur = self.index.get();
        let next = if forward {
            let v = cur.wrapping_add(1);
            if (v as usize) < n { v } else { 0 }
        } else if cur == 0 {
            (n.trunc::<u32>()).wrapping_sub(1)
        } else {
            cur - 1
        };
        self.index.set(next);
        let key = self.tips.borrow()[next as usize];
        self.go_to_tip(&key);
    }
    /// Shows a tip: the text of property `0x6a3e9d02` (a string key) is sent to the HTML window, along with the tip's URL `sc4://0x%08x_0x%08x_0x%08x.html`.
    pub fn go_to_tip(&self, key: &PersistResourceKey) {
        let Some(rm) = av_iface::prelude::ctx().try_rm() else { return };
        let Some(html) = self.html.borrow().clone() else { return };
        let Some(ex) = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*rm, key) else { return };
        let holder = ex.as_isc_property_holder();
        let Some(text_key) = property_value_key(holder.as_deref(), 0x6a3e_9d02) else { return };
        let text = ::av_lib::sl_string::SLString::from_key(&text_key, true);
        let url = format!("sc4://0x{:08x}_0x{:08x}_0x{:08x}.html", key.type_id, key.group_id, key.instance_id);
        html.set_html(text.string.as_str().as_bytes(), &EngineString::from_str(&url), 0);
    }
    /// Matches the message's class as a 64-bit value and its ID as a 32-bit value.
    pub fn do_command(&self, msg: &Message) -> bool {
        if msg.p1 != u64::from(COMMAND_CLASS) {
            return false;
        }
        match msg.p2.trunc::<u32>() {
            ID_NEXT => self.go_to_next_tip(true),
            ID_PREV => self.go_to_next_tip(false),
            ID_CLOSE_A | ID_CLOSE_B | ID_CLOSE_C => self.end_dialog(),
            _ => return false,
        }
        true
    }
    /// Does nothing without the window. Marks the tip dialog as shown. If the HTML child window (`0xaa3be17e`) exists, releases any existing HTML window and creates a new one from class `0xaa12e5f5` / `0x4a11fd4a`. Once created, it takes the child's area, clears flags 64, 4 and 8, and is added as a child of the window.
    /// Then loads all exemplars. The tip whose instance matches the last-shown tip in preferences becomes the index, and the next tip is shown (or the first, if none is found).
    pub fn init_dialog(&self) {
        let Some(w) = self.win.borrow().clone() else { return };
        HAS_BEEN_SHOWN.with(|c| c.set(true));
        if let Some(child) = w.get_child_window_from_id(HTML_PLACEHOLDER_ID) {
            drop(self.html.borrow_mut().take());
            let html = crate::win_advice_list::gzcom_create_html_win(
                crate::win_advice_list::CLSID_GZ_WIN_HTML,
                crate::win_advice_list::IID_IGZ_WIN_HTML,
            );
            *self.html.borrow_mut() = html.clone();
            if let Some(html) = html {
                let area = child.get_area();
                html.as_igz_win().expect("cIGZWinHTML::AsIGZWin").set_area_rect(&area);
                html.set_style(64);
                html.set_style(4);
                html.set_style(8);
                let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
                w.child_add(&hw);
            }
        }
        Self::load_all_exemplar_data(Some(self));
        let n = self.tips.borrow().len();
        if n != 0 {
            let want = crate::time_display_mini_window_win_proc::preferences_u32(PREFS_LAST_TIP);
            let found = self.tips.borrow().iter().position(|k| k.instance_id == want);
            if let Some(i) = found {
                self.index.set(i.trunc::<u32>());
            }
        }
        self.go_to_next_tip(true);
    }
    /// Does nothing without the window. Holds an extra reference during teardown. Writes the checkbox's checked state into the preferences show-tips byte; if tips are present, stores the current tip's instance in preferences.
    /// Clears the window proc. A modal window (flag 4096) gets close message 15 posted with argument 1 through the window manager; otherwise it is removed from its parent.
    /// Releases the held window, proc and HTML references, then its own.
    pub fn end_dialog(&self) {
        let Some(w) = self.win.borrow().clone() else { return };
        self.add_ref();
        let btn = w.get_child_as(SHOW_TIPS_BUTTON_ID, av_win::ids::IID_IGZWINBTN);
        if let Some(b) = btn.as_ref() {
            use av_win::controls::btn::WinBtnInterface;
            let checked = av_win::controls::btn::as_btn(&**b).expect("cIGZWinBtn").is_checked();
            crate::time_display_mini_window_win_proc::preferences_set_u8(PREFS_SHOW_TIPS, u8::from(checked));
        }
        let cur = {
            let tips = self.tips.borrow();
            (!tips.is_empty()).then(|| tips[self.index.get() as usize].instance_id)
        };
        if let Some(inst) = cur {
            crate::time_display_mini_window_win_proc::preferences_set_u32(PREFS_LAST_TIP, inst);
        }
        av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(None);
        let wm = w.get_window_manager();
        if w.get_flag(4096) {
            wm.expect("cIGZWinMgr (unchecked)").win_msg_post(15, w.win().handle(), 1);
        } else {
            let parent = w.get_parent_win().expect("GetParentWin (unchecked)");
            parent.child_delete(&w);
        }
        drop(self.win.borrow_mut().take());
        drop(self.html.borrow_mut().take());
        self.release();
        drop(btn);
    }
    /// Convenience form that opens the dialog and discards the proc.
    pub fn do_modeless_win() -> bool {
        Self::do_modeless_win_out(None)
    }
    /// Returns false without the app window, or if the tip window is already a child of it.
    /// Otherwise creates the dialog from its script in the app window; returns false on failure.
    /// On success: creates the proc (count 1), keeps the window, brings it to the front, clears
    /// flag `0x800`, and sets the proc, which sends attach and runs init. If an out slot was given,
    /// the proc is stored there; otherwise it is released. Releases the window and returns true.
    /// Unlike the original game, this port creates the window with the three-argument form and
    /// queries for the window generator; the window is the generator's own window. The reference
    /// the original adds when setting the proc is held here by the Rc instead.
    pub fn do_modeless_win_out(out: Option<&mut Option<Rc<Self>>>) -> bool {
        // The app window, checked for presence before use; set during app init.
        let Some(app) = ctx().try_win_sc4_app_win() else { return false };
        if app.get_child_window_from_id_recursive(DIALOG_ID).is_some() {
            return false;
        }
        let key = PersistResourceKey { type_id: 0, group_id: DIALOG_GROUP, instance_id: DIALOG_INSTANCE };
        let Some(w) = ::av_lib::utility::game_create_window_from_script(&key, Some(&app), DIALOG_ID)
            .filter(|w| av_win::controls::r#gen::as_win_gen(&**w).is_some())
        else {
            return false;
        };
        let proc = Self::new();
        *proc.win.borrow_mut() = Some(w.clone());
        w.pull_to_front();
        w.set_flag(DIALOG_CLEARED_FLAG, false);
        proc.add_ref();
        let p: Rc<dyn WinProcInterface> = proc.clone();
        av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(Some(p));
        match out {
            Some(o) => *o = Some(proc),
            None => {
                proc.release();
            }
        }
        true
    }
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, unsigned&): passthrough to the av_lib port
/// (`SCPropertyHelp::get_property_value_uint32`); `Some` when it returns true. A null holder is the
/// original's crash (`GetProperty` without a check).
fn property_value_u32(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<u32> {
    let h = h.expect("GetPropertyValue(unsigned&) with a NULL cISCPropertyHolder: the original crashes");
    let mut v = 0u32;
    ::av_lib::property::PropertyHelp::get_property_value_uint32(h, id, &mut v).then_some(v)
}

/// Looks up the resource-key value of a property through the av_lib helper. A missing holder is passed straight through to the helper.
fn property_value_key(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<PersistResourceKey> {
    let h = h.expect("GetPropertyValue(key&) with a NULL cISCPropertyHolder: the original crashes");
    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    ::av_lib::property::PropertyHelp::get_property_value_key(h, id, &mut key).then_some(key)
}

/// Releases the object's held references and its tip list.
impl Drop for TipOfTheDayWinProc {
    fn drop(&mut self) {}
}

impl WinProcInterface for TipOfTheDayWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        TipOfTheDayWinProc::query_interface(self, iid)
    }
    /// Handles messages for this dialog's window: attach runs `init_dialog`, detach does nothing, and command messages go to `do_command`.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let Some(w) = self.win.borrow().clone() else { return false };
        if !av_win::win::same(&w, win) {
            return false;
        }
        match msg.msg_type {
            MSG_WINPROC_DETACH => true,
            MSG_WINPROC_ATTACH => {
                self.init_dialog();
                true
            }
            MSG_COMMAND => self.do_command(msg),
            _ => false,
        }
    }
}

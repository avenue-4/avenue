use av_iface::msg::{self, MessageId, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::utility::UtilityServices;
use av_iface::*;
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::r#gen as wgen;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;
use framework::message2::MessageServer2Interface;

use crate::video_preferences::{PreferencesBytes, preferences_bytes};

/// Interface identifier for `WinProcInterface`.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// The ID of the button type used for lookups.
pub const IID_IGZWINBTN: u32 = av_win::ids::IID_IGZWINBTN;
/// Script group of the window: type 0.
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// Game window info for the type 0 entry: `(type, script instance, ID)`.
pub const GAME_WINDOW_INFO: (u32, u32, u32) = (0, 0x0a7d_f315, 0x2a57_db82);
/// Value posted at the end of the modal dialog: 15.
pub const MSG_END_MODAL: u32 = 15;
/// Parameter 1 of the handled type 3 message, compared as a full 64-bit value.
pub const MSG_CONTROL_NOTIFY: u64 = 0x2872_59f6;
/// Message posted to the spMS2 by OK (`HandleControlMessage`, `589021073`).
pub const MSG_PREFERENCES_CHANGED: u32 = <msg::PreferencesChanged as MessageId>::ID;
/// Message of the `SendMessage2` of button 0xea57db7f (`-1405403226`).
pub const MSG_GAME_PREFS_EXIT: u32 = <msg::GamePrefsExit as MessageId>::ID;

/// Control IDs for the dialog, used when showing it and handling its messages.
pub mod id {
    pub const CANCEL: u32 = 0x6a57_da48;
    pub const OK: u32 = 0xea57_da59;
    pub const CREDITS: u32 = 0x0a57_da65;
    /// Parent's button: shows page 0x2a57db84 and hides 0x2a57dc83.
    pub const PAGE_A: u32 = 0xea57_db7e;
    /// Parent's button: with spSC4, SendMessage2(0xac3b3fa6) and closes.
    pub const EXIT: u32 = 0xea57_db7f;
    /// Button: shows 0x2a57dc83 and hides 0x2a57db84; disabled with a city.
    pub const PAGE_B: u32 = 0xea5e_99d9;
    /// The two pages (SetFlag(1, ...)).
    pub const PAGE_WIN_B: u32 = 0x2a57_dc83;
    pub const PAGE_WIN_A: u32 = 0x2a57_db84;
    /// The five buttons tied to bytes of preferences, in the original's order.
    /// The "Mods" button on Credits' row exists only in Avenue, not in the original game.
    pub const MODS: u32 = 0x6d6f_ffd0;
    pub const PREF_BUTTONS: [(u32, usize); 5] =
        [(0x4a7f_19f2, 0xf08), (0x4a7f_19f3, 0xf09), (0x4a7f_19f4, 0x4ec), (0x4a7f_19f5, 0xf0b), (0x4a7f_19f6, 0xf0a)];
}

/// The WinMgrInterface of `DoModalWin` (`SysServPtr<WinMgrInterface, 0x5a4, 0xa417445e>`): the original
/// does not test it.
fn win_mgr() -> Rc<dyn av_win::mgr::WinMgrInterface> {
    ::av_lib::utility::win_mgr().expect("cRZSysServPtr<cIGZWinMgr> (the original does not test it)")
}

thread_local! {
    /// Whether the dialog is currently displayed.
    static DISPLAYED: Cell<bool> = const { Cell::new(false) };
    /// Whether the static data has been initialized.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Reports whether the dialog is displayed.
pub fn is_displayed() -> bool {
    DISPLAYED.with(std::cell::Cell::get)
}

/// Sets whether the dialog is marked as displayed; the tests open the dialog this way.
pub fn set_displayed(v: bool) {
    DISPLAYED.with(|c| c.set(v));
}

/// Sets the static-initialized flag, for the tests.
pub fn set_static_initialized(v: bool) {
    STATIC_INITIALIZED.with(|c| c.set(v));
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The preferences window procedure. It holds the window, the preferences bytes, and a reference
/// count.
pub struct GamePreferencesWinProc {
    pub me: Weak<Self>,
    /// The window, held as a window reference (in Avenue the window is the `WinRef`, and `AsWin`
    /// is the window itself).
    pub win: RefCell<Option<WinRef>>,
    /// The preferences bytes shared with the dialog.
    pub prefs: RefCell<Option<Rc<dyn PreferencesBytes>>>,
    ref_count: Cell<u32>,
}

impl GamePreferencesWinProc {
    /// Creates the window proc with its 20 bytes from the window field onward zeroed, so the window, preferences and count start empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            win: RefCell::new(None),
            prefs: RefCell::new(None),
            ref_count: Cell::new(0),
        })
    }

    /// Returns true for interface ID 1 and for the `WinProcInterface` ID, both mapping to self at offset 0.
    /// The reference is handled by cloning the Rc of whoever asks; `WinProcInterface::query_interface` in av_win is only the predicate, as in its sibling implementations.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the count while it is 2 or more; otherwise runs final release and returns 0.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        self.final_release();
        0
    }
    /// The reference count, for the tests.
    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }
    /// Runs shutdown and releases the window. The memory belongs to the Rc.
    pub fn final_release(&self) {
        self.shutdown();
        let w = self.win.borrow_mut().take();
        drop(w);
    }
    /// Forgets the preferences reference and returns true.
    pub fn shutdown(&self) -> bool {
        *self.prefs.borrow_mut() = None;
        true
    }

    fn window(&self) -> WinRef {
        // The original calls f8->AsWin without testing f8.
        self.win.borrow().clone().expect("cSC4GamePreferencesWinProc: window (+0x8) null")
    }

    /// Only acts when the dialog is open.
    /// Takes a reference while working. If there is a window and a manager, posts the end of the modal (15, window, 1) when it is modal, then destroys the manager.
    /// Releases the window, clears the displayed flag and releases the reference.
    pub fn end_dialog(&self) {
        if !is_displayed() {
            return;
        }
        self.add_ref();
        let w = self.win.borrow().clone();
        if let Some(w) = w {
            if let Some(wm) = w.get_window_manager() {
                if w.get_flag(av_win::flags::MODAL) {
                    wm.win_msg_post(MSG_END_MODAL, w.win().handle(), 1);
                }
                wm.destroy_window(&w);
            }
            let old = self.win.borrow_mut().take();
            drop(old);
        }
        DISPLAYED.with(|c| c.set(false));
        self.release();
    }

    /// Pauses the simulation and clock with an automatic pause guard (arguments 0, 0, 1, 1).
    /// Keeps the current focus and holds the window with a reference, without checking that the window is set.
    /// Restores the saved position, gives focus to the window, runs the modal loop, records the position, and restores the old focus if it is still valid.
    /// Ends the dialog, releases the window and always returns true.
    pub fn do_modal_win(&self) -> bool {
        let _pause = ::av_lib::utility::GameAutoPause::new(false, false, true, true);
        let wm = win_mgr();
        let focus = wm.get_focus();
        let w = self.window();
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        wm.set_focus(Some(&w));
        wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
        self.end_dialog();
        drop(w);
        true
    }

    /// Shows the dialog of the given kind. The first call initializes the statics; if already open, returns true. Only type 0 exists; other kinds return false.
    /// Releases any previous window, creates the script's window generator, and sizes it to the parent's size (640x480 without a parent).
    /// Hides page 0x2a57dc83 and shows page 0x2a57db84.
    /// If there are preferences (taking them here if still unset), enables the five buttons according to the preference bytes. Connects the controls to the window: 0xea5e99d9 is enabled only without a city, and disabled with one. Also connects the parent's two buttons.
    /// Marks the dialog displayed and makes this the window's winproc.
    /// Quirk kept as-is: the success path returns false.
    pub fn show_dialog(&self, kind: u32) -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            STATIC_INITIALIZED.with(|c| c.set(true));
            DISPLAYED.with(|c| c.set(false));
        } else if is_displayed() {
            return true;
        }
        if kind != 0 {
            return false;
        }
        let (_, instance, win_id) = GAME_WINDOW_INFO;
        let key = PersistResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: instance };
        let old = self.win.borrow_mut().take();
        drop(old);
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        // CreateWindowFromScript(key, 0, id, WinGenInterface, &f8): the three-argument form and the
        // The interface lookup for WinGenInterface.
        let Some(w) = ::av_lib::utility::create_window_from_script_key(&key, None, win_id, &svc) else { return false };
        if wgen::as_win_gen(&*w).is_none() {
            return false;
        }
        *self.win.borrow_mut() = Some(w.clone());
        let (width, height) = match w.get_parent_win() {
            Some(p) => (p.get_w(), p.get_h()),
            None => (640, 480),
        };
        w.set_w(width);
        w.set_h(height);
        let child = |cid: u32| w.get_child_window_from_id_recursive(cid).expect("ShowDialog: script control");
        child(id::PAGE_WIN_B).set_flag(1, false);
        child(id::PAGE_WIN_A).set_flag(1, true);
        if self.prefs.borrow().is_none() {
            let p = preferences_bytes();
            *self.prefs.borrow_mut() = p;
        }
        let prefs = self.prefs.borrow().clone();
        if let Some(p) = prefs {
            for &(cid, off) in &id::PREF_BUTTONS {
                toggle(&*w, cid, p.u8_at(off) != 0);
            }
            for cid in [id::CANCEL, id::OK, id::CREDITS] {
                child(cid).set_notification_target(Some(&w));
            }
            if let Some(b) = w.get_child_as_recursive(id::PAGE_B, IID_IGZWINBTN) {
                if ctx().try_city().is_none() {
                    b.set_notification_target(Some(&w));
                } else {
                    b.set_flag(2, false);
                }
            }
            for cid in [id::PAGE_A, id::EXIT] {
                // Unlike the original game, a missing parent or button here is treated as a
                // failure.
                let parent = w.get_parent_win().expect("ShowDialog: parent of the window");
                let c = parent.get_child_window_from_id_recursive(cid).expect("ShowDialog: parent's button");
                c.set_notification_target(Some(&w));
            }
        }
        // The Mods screen exists only in Avenue, and the button is added only when a mod was discovered.
        // It is added outside the preferences test, so the button does not depend on the preferences bytes.
        add_mods_button(&w);
        DISPLAYED.with(|c| c.set(true));
        if let (Some(g), Some(me)) = (wgen::as_win_gen(&*w), self.me.upgrade()) {
            g.set_win_proc(Some(me as Rc<dyn WinProcInterface>));
        }
        false
    }

    /// Handles a control message by ID. Cancel closes the dialog.
    /// 0xea57db7f, when there is a game handle, sends 0xac3b3fa6 and closes; without one it does nothing.
    /// Credits opens the credits dialog modally and then returns focus.
    /// OK writes the five buttons into the preferences (if present), posts 0x231bbf91 to the MS2 handle, saves the preferences via the game handle, and closes.
    /// 0xea5e99d9 and 0xea57db7e swap the visible page.
    /// Always returns true.
    pub fn handle_control_message(&self, cid: u32) -> bool {
        match cid {
            id::EXIT => {
                if ctx().try_sc4().is_none() {
                    return true;
                }
                let ms2 = sl_ms2();
                let svc = UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
                ::av_lib::utility::send_message2(MSG_GAME_PREFS_EXIT, 0, 0, 0, 0, None, &svc);
            }
            id::CREDITS => {
                let wm = win_mgr();
                let focus = wm.get_focus();
                let c = crate::credits::CreditsWinProc::new();
                c.add_ref();
                c.show_dialog(0);
                c.do_modal_win();
                if wm.is_window_valid(focus.as_ref()) {
                    wm.set_focus(focus.as_ref());
                }
                c.release();
                return true;
            }
            id::MODS => {
                // The Mods screen exists only in Avenue. It opens modal over this dialog, and focus
                // returns afterwards as it does for Credits.
                let wm = win_mgr();
                let focus = wm.get_focus();
                crate::mods_screen::open_modal();
                if wm.is_window_valid(focus.as_ref()) {
                    wm.set_focus(focus.as_ref());
                }
                return true;
            }
            id::CANCEL => {}
            id::OK => {
                let prefs = self.prefs.borrow().clone();
                if let Some(p) = prefs {
                    let w = self.window();
                    for &(bid, off) in &id::PREF_BUTTONS {
                        if let Some(c) = w.get_child_as_recursive(bid, IID_IGZWINBTN) {
                            let b = btn::as_btn(&*c).expect("cIGZWinBtn");
                            p.set_u8(off, u8::from(b.is_on()));
                        }
                    }
                }
                let ms2 = sl_ms2().expect("SL::spMS2");
                ms2.post(&msg::PreferencesChanged::default(), false);
                // AddRef tests spSC4; the call does not.
                let app = ctx().sc4();
                app.save_preferences();
                self.end_dialog();
                drop(app);
                return true;
            }
            id::PAGE_B | id::PAGE_A => {
                // Unlike the original game, a missing page window here is treated as a failure.
                let b_visible = cid == id::PAGE_B;
                let w = self.window();
                w.get_child_window_from_id_recursive(id::PAGE_WIN_B).expect("page 0x2a57dc83").set_flag(1, b_visible);
                let w = self.window();
                w.get_child_window_from_id_recursive(id::PAGE_WIN_A).expect("page 0x2a57db84").set_flag(1, !b_visible);
                return true;
            }
            _ => return true,
        }
        self.end_dialog();
        true
    }
}

/// One button per child lookup by id: toggled on or off.
fn toggle(w: &dyn WinInterface, cid: u32, on: bool) {
    let Some(c) = w.get_child_as_recursive(cid, IID_IGZWINBTN) else { return };
    let Some(b) = btn::as_btn(&*c) else { return };
    if on {
        b.toggle_on();
    } else {
        b.toggle_off();
    }
}

/// Checks whether the control ID (compared as 32 bits) is one that is forwarded, plus the Mods button.
fn handles_control(cid: u32) -> bool {
    matches!(cid, id::PAGE_A | id::EXIT | id::OK | id::PAGE_B | id::CANCEL | id::CREDITS | id::MODS)
}

/// The "Mods" button on Credits' row exists only in Avenue. It is added to the same parent when the
/// mod system booted with at least one mod discovered (a compiled-in code mod or a mods-folder one,
/// [`crate::mods_screen::has_mods`]). With no mods, or no mod host at all, the dialog stays as in
/// the original game.
/// Automated runs boot it on empty folders (`avenue::mod_boot::isolate`), so they list the
/// compiled-in code mods, every one off.
/// Built from a one-line UI script like the Mods screen.
pub(crate) fn add_mods_button(w: &WinRef) {
    if !crate::mods_screen::has_mods() || w.get_child_window_from_id_recursive(id::MODS).is_some() {
        return;
    }
    let Some(credits) = w.get_child_window_from_id_recursive(id::CREDITS) else { return };
    let Some(parent) = credits.get_parent_win() else { return };
    let (left, right) = mods_button_span(&credits.get_area(), parent.get_w());
    let a = credits.get_area();
    // The same retail push button skin as Credits, Accept and Cancel.
    let script = crate::mods_screen::layout::retail_button_script(id::MODS, [left, a.top, right, a.bottom], "Mods");
    let created = crate::mods_screen::windows_from_script(&script, Some(&parent));
    crate::mods_screen::apply_fonts(&created, w);
}

/// The Mods button's left and right in Credits' parent (`parent_w` wide): to the right of Credits,
/// at most Credits' width, inside the parent; left of it when the right has no room. On the
/// retail dialog (integ-11, the Mac) Credits spans the left 270 of a 372-wide panel, so a button
/// to its left was outside the panel, clipped and never seen; the right leaves 87.
pub(crate) fn mods_button_span(credits: &framework::math::Rect, parent_w: i32) -> (i32, i32) {
    const GAP: i32 = 8;
    const MIN_W: i32 = 48;
    let width = credits.right - credits.left;
    let left = credits.right + GAP;
    let right = (left + width).min(parent_w - GAP);
    if right - left >= MIN_W {
        return (left, right);
    }
    let right = credits.left - GAP;
    ((right - width).max(GAP), right)
}

impl WinProcInterface for GamePreferencesWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        GamePreferencesWinProc::query_interface(self, iid)
    }
    /// Only handles messages for this dialog's own window (compared by pointer) and only while it is visible.
    /// Only type 3 messages are handled; other types return false.
    /// When parameter 1 (compared as a full 64-bit value) is 0x287259f6 and the control ID is one of the six handled IDs, dispatches to `handle_control_message`.
    /// Type 3 always returns true.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let mine = self.window();
        if !std::ptr::addr_eq(Rc::as_ptr(&mine), std::ptr::from_ref::<dyn WinInterface>(win)) {
            return false;
        }
        if !win.is_visible() || msg.msg_type != 3 {
            return false;
        }
        if msg.p1 != MSG_CONTROL_NOTIFY {
            return true;
        }
        let cid = msg.p2.trunc::<u32>();
        if handles_control(cid) {
            self.handle_control_message(cid);
        }
        true
    }
}

use av_iface::msg::{self, MessageId, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::r#gen as wgen;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::message2::MessageServer2Interface;

/// Window-procedure interface, answered by `query_interface`.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// The button interface ID used for every button search (`get_child_as_recursive`, `34832`).
pub const IID_IGZWINBTN: u32 = av_win::ids::IID_IGZWINBTN;
/// Script group of the window; type 0.
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// Interface ID for the window generator, which builds the window from its script.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// Message posted at the end of the modal dialog (value 15).
pub const MSG_END_MODAL: u32 = 15;

/// Window description for the type 0 entry: type, script instance, and window ID.
pub const VIDEO_WINDOW_INFO: (u32, u32, u32) = (0, 0x8a7e_052f, 0x2a57_cb82);

/// Byte offsets in `Preferences`. The video preferences block is at the first offset listed
/// below.
pub mod pref {
    /// Text "precisa reiniciar" ("needs restart").
    pub const F0C: usize = 0xf0c;
    pub const F0D: usize = 0xf0d;
    pub const F0E: usize = 0xf0e;
    pub const F0F: usize = 0xf0f;
    pub const F10: usize = 0xf10;
    pub const F11: usize = 0xf11;
    pub const F12: usize = 0xf12;
    pub const F13: usize = 0xf13;
    pub const F14: usize = 0xf14;
    pub const F15: usize = 0xf15;
    pub const F16: usize = 0xf16;
    pub const F18: usize = 0xf18;
    /// int largura
    pub const WIDTH: usize = 0xf1c;
    /// int altura
    pub const HEIGHT: usize = 0xf20;
    /// int color depth
    pub const DEPTH: usize = 0xf24;
    pub const F28: usize = 0xf28;
}

/// Button IDs used by the preferences dialog.
pub mod id {

    pub const F0D: [u32; 3] = [0x6a57_da49, 0x6a57_da4a, 0x6a57_da4b];
    pub const F0E: [u32; 3] = [0x6a57_da4c, 0x6a57_da4d, 0x6a57_da4e];
    pub const F16: [u32; 3] = [0x2ab6_c373, 0x2ab6_c374, 0x2ab6_c375];
    pub const F0F: [u32; 3] = [0x6a57_da4f, 0x6a57_da50, 0x6a57_da51];
    pub const F11: u32 = 0x6a57_da54;
    pub const F12: u32 = 0x6a57_da55;
    pub const F15: u32 = 0x6a57_da56;
    pub const F14: u32 = 0x6a57_da60;
    pub const F18: u32 = 0x0a8b_7e00;
    pub const F13: [u32; 2] = [0x6a57_da57, 0x6a57_da58];
    /// `v177 - 1417552170` with v177 = -1, 0, 1.
    pub const F28: [u32; 3] = [0xab81_ded5, 0xab81_ded6, 0xab81_ded7];
    pub const F10: [u32; 3] = [0x0b85_cf92, 0x2b85_cf9f, 0x2b85_cfaa];
    pub const RESOLUTION: [u32; 4] = [0x6a57_da5a, 0x6a57_da5b, 0x6a57_da5c, 0x6a57_da5d];
    /// [16 bits, 32 bits]
    pub const DEPTH: [u32; 2] = [0x2ab6_c376, 0x2ab6_c377];
    /// `ShowDialog`: the notification target is set for each ID in the original's order (the first
    /// 35); the last four are set flag (1, false), set flag (1, true), and hide window twice.
    pub const NOTIFY: [u32; 39] = [
        0xea57_da6f,
        0xea57_da59,
        0x6a57_da48,
        0x6a57_da49,
        0x6a57_da4a,
        0x6a57_da4b,
        0x6a57_da4c,
        0x6a57_da4d,
        0x6a57_da4e,
        0x6a57_da4f,
        0x6a57_da50,
        0x6a57_da51,
        0x2ab6_c373,
        0x2ab6_c374,
        0x2ab6_c375,
        0x2ab6_c376,
        0x2ab6_c377,
        0x6a57_da54,
        0x6a57_da55,
        0x6a57_da56,
        0x6a57_da57,
        0x6a57_da58,
        0x6a57_da5a,
        0x6a57_da5b,
        0x6a57_da5c,
        0x6a57_da5d,
        0xea5e_99d9,
        0x6a57_da60,
        0x0a8b_7e00,
        0xab81_ded5,
        0xab81_ded6,
        0xab81_ded7,
        0x0b85_cf92,
        0x2b85_cf9f,
        0x2b85_cfaa,
        0x2a57_cb83,
        0x2a57_cb84,
        0x2ab6_c376,
        0x2ab6_c377,
    ];
}

/// The bytes of `Preferences` that the dialog reads and writes, held in `prefs`.
/// It is the `PreferencesBytesInterface` trait of av_iface, the type of `prefs`.
pub use av_iface::app::PreferencesBytesInterface as PreferencesBytes;
use framework::cast::*;

/// Returns the nth native resolution (width, height) of the display the graphics system was set up with. Entries are 12-byte records {w, h, ?}. Returns zeros before a display exists, like the zeroed static.
fn native_resolution(n: usize) -> (i32, i32) {
    graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
        graphic::ids::SERVICE_GZGRAPHICSYSTEM,
    )
    .and_then(|gs| gs.platform())
    .map_or((0, 0), |d| {
        let (w, h) = d.nth_native_resolution(n);
        (w.cast_signed(), h.cast_signed())
    })
}

thread_local! {
    /// Whether the dialog is currently displayed.
    static DISPLAYED: Cell<bool> = const { Cell::new(false) };
    /// Whether the static state has been initialized.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// `mbDisplayed`.
pub fn is_displayed() -> bool {
    DISPLAYED.with(std::cell::Cell::get)
}

/// Sets the displayed flag, as showing and ending the dialog do. The tests open the dialog this way.
pub fn set_displayed(v: bool) {
    DISPLAYED.with(|c| c.set(v));
}

/// `SL::spPreferences` as `PreferencesBytes` (see the seam above).
pub fn preferences_bytes() -> Option<Rc<dyn PreferencesBytes>> {
    ctx().try_preferences()
}

/// The video preferences window procedure. Its fields are the window procedure interface, the
/// window, the preferences bytes, the reference count, the chosen values, and the first-time flag.
pub struct VideoPreferencesWinProc {
    pub me: Weak<Self>,
    /// The dialog window, a `WinRef` in this port. Asking it for its window interface returns the
    /// window itself.
    pub win: RefCell<Option<WinRef>>,
    /// The preferences bytes that the dialog reads and writes.
    pub prefs: RefCell<Option<Rc<dyn PreferencesBytes>>>,
    ref_count: Cell<u32>,
    /// Holds the initial value, which is set when the preferences flag equals 1.
    pub initial_flag_f14: Cell<u16>,
    /// Holds the initial value of a preferences option.
    pub initial_option_f13: Cell<u16>,
    /// The initial depth.
    pub initial_depth: Cell<u16>,
    /// Holds the initial value of a preferences option.
    pub initial_option_f16: Cell<u16>,
    /// The initial width.
    pub initial_width: Cell<u16>,
    /// The initial height.
    pub initial_height: Cell<u16>,
    /// Only `set_preference_options` writes this, recording whether a restart is needed.
    pub needs_restart: Cell<u8>,
    /// Holds whether the preferences flag is not 1 when the dialog starts.
    pub initial_not_f15: Cell<u16>,
    /// `set_buttons_based_on_preferences` still keeps the values; it clears this itself at the end.
    pub first_time: Cell<u8>,
}

impl VideoPreferencesWinProc {
    /// Constructor: zeroes the fields from `win` through `needs_restart`, clears `initial_not_f15`,
    /// and sets `first_time` to 1.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            win: RefCell::new(None),
            prefs: RefCell::new(None),
            ref_count: Cell::new(0),
            initial_flag_f14: Cell::new(0),
            initial_option_f13: Cell::new(0),
            initial_depth: Cell::new(0),
            initial_option_f16: Cell::new(0),
            initial_width: Cell::new(0),
            initial_height: Cell::new(0),
            needs_restart: Cell::new(0),
            initial_not_f15: Cell::new(0),
            first_time: Cell::new(1),
        })
    }

    /// Returns true for the window-procedure interface ID. Both interfaces are at the start of the
    /// struct.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_IGZWINPROC
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the count while it is at least 2. Otherwise runs final release and returns 0.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        self.final_release();
        0
    }
    /// Runs shutdown, then the delete, which releases `win`. The memory belongs to the Rc.
    pub fn final_release(&self) {
        self.shutdown();
        let w = self.win.borrow_mut().take();
        drop(w);
    }
    /// Forgets the preferences reference (spPreferences).
    pub fn shutdown(&self) -> bool {
        *self.prefs.borrow_mut() = None;
        true
    }

    fn window(&self) -> WinRef {
        // The original calls f8->AsWin without testing f8.
        self.win.borrow().clone().expect("cSC4VideoPreferencesWinProc: window (+0x8) null")
    }

    /// Only acts while the dialog is open. Takes a temporary reference. If the window and its manager exist, posts the end-of-modal message (15, window, 1) when the window is modal (flag 0x1000), then destroys it. Releases the window, clears the displayed flag, and drops the temporary reference.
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

    /// Returns true when there is no window. Otherwise pauses the simulation and clock (auto game pause with 0, 0, 1, 1), saves the current focus, restores the saved window position, focuses the window, runs the modal loop, saves the position, restores the old focus if it is still valid, and ends the dialog. Returns true.
    pub fn do_modal_win(&self) -> bool {
        if self.win.borrow().is_none() {
            return true;
        }
        let _pause = ::av_lib::utility::GameAutoPause::new(false, false, true, true);
        let wm = av_win::services::wm().expect("cIGZWinMgr");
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
        true
    }

    /// Shows the dialog of the given type. The first call initializes the statics. If the dialog is already open, returns true. Only type 0 exists; other types return false.
    /// Releases any old window, creates the window from its script, and sizes it to the parent's size (640x480 without a parent). Fetches the preferences if not held yet, marks the dialog displayed, becomes its window procedure, sets the buttons, and connects the controls.
    /// Quirk kept deliberately: the success path returns false.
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
        let (_, instance, win_id) = VIDEO_WINDOW_INFO;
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
        if self.prefs.borrow().is_none() {
            let p = preferences_bytes();
            *self.prefs.borrow_mut() = p;
        }
        DISPLAYED.with(|c| c.set(true));
        if let (Some(g), Some(me)) = (wgen::as_win_gen(&*w), self.me.upgrade()) {
            g.set_win_proc(Some(me as Rc<dyn WinProcInterface>));
        }
        self.set_buttons_based_on_preferences();
        let child = |cid: u32| w.get_child_window_from_id_recursive(cid).expect("ShowDialog: script control");
        for &cid in &id::NOTIFY[..35] {
            child(cid).set_notification_target(Some(&w));
        }
        child(id::NOTIFY[35]).set_flag(1, false);
        child(id::NOTIFY[36]).set_flag(1, true);
        child(id::NOTIFY[37]).hide_window();
        child(id::NOTIFY[38]).hide_window();
        false
    }

    /// Turns the buttons on or off according to the preferences. On the first call, keeps the values
    /// in the fields from `initial_flag_f14` through `initial_not_f15`.
    pub fn set_buttons_based_on_preferences(&self) {
        let prefs = self.prefs.borrow().clone();
        if let Some(p) = prefs {
            let w = self.window();
            let first = self.first_time.get() != 0;
            let b = |off: usize| p.u8_at(off);
            radio3(&*w, &id::F0D, b(pref::F0D));
            radio3(&*w, &id::F0E, b(pref::F0E));
            let v = b(pref::F16);
            radio3(&*w, &id::F16, v);
            if first && (1..=3).contains(&v) {
                self.initial_option_f16.set(u16::from(v) - 1);
            }
            radio3(&*w, &id::F0F, b(pref::F0F));
            av_win::controls::utils::set_button_toggle_state(&*w, id::F11, b(pref::F11) == 1);
            av_win::controls::utils::set_button_toggle_state(&*w, id::F12, b(pref::F12) == 1);
            if toggle(&*w, id::F15, b(pref::F15) == 1) && first {
                self.initial_not_f15.set(u16::from(b(pref::F15) != 1));
            }
            if toggle(&*w, id::F14, b(pref::F14) == 1) && first {
                self.initial_flag_f14.set(u16::from(b(pref::F14) == 1));
            }
            av_win::controls::utils::set_button_toggle_state(&*w, id::F18, b(pref::F18) == 1);
            match b(pref::F13) {
                1 => {
                    toggle(&*w, id::F13[0], true);
                    toggle(&*w, id::F13[1], false);
                    if first {
                        self.initial_option_f13.set(1);
                    }
                }
                0 => {
                    toggle(&*w, id::F13[0], false);
                    toggle(&*w, id::F13[1], true);
                    if first {
                        self.initial_option_f13.set(0);
                    }
                }
                _ => {}
            }
            // `v177 == ff28 - 1`: unsigned contra int (ff28 = 0 nunca casa).
            let sel = (i32::from(b(pref::F28)) - 1).cast_unsigned();
            for (k, &cid) in id::F28.iter().enumerate() {
                toggle(&*w, cid, k.trunc::<u32>() == sel);
            }
            let f10 = b(pref::F10);
            for (k, &cid) in id::F10.iter().enumerate() {
                toggle(&*w, cid, f10 as usize == k + 1);
            }
            let res: [(i32, i32); 4] =
                [native_resolution(0), native_resolution(1), native_resolution(2), native_resolution(3)];
            let (width, height) = (p.i32_at(pref::WIDTH), p.i32_at(pref::HEIGHT));
            let hit = res.iter().position(|&(rw, rh)| width == rw && height == rh);
            for (k, &cid) in id::RESOLUTION.iter().enumerate() {
                toggle(&*w, cid, hit == Some(k));
            }
            if first {
                let (sw, sh) = match hit {
                    Some(k) => res[k],
                    None => (width, height),
                };
                self.initial_width.set(sw.trunc::<u16>());
                self.initial_height.set(sh.trunc::<u16>());
            }
            let depth = p.i32_at(pref::DEPTH);
            if depth == 16 || depth == 32 {
                toggle(&*w, id::DEPTH[0], depth == 16);
                toggle(&*w, id::DEPTH[1], depth == 32);
            }
            if first {
                self.initial_depth.set(depth.trunc::<u16>());
            }
        }
        self.first_time.set(0);
    }
}

/// One button per GetChildAsRecursive(id, WinBtnInterface): `ToggleOn` or `ToggleOff`. Returns whether it was found.
fn toggle(w: &dyn WinInterface, cid: u32, on: bool) -> bool {
    let Some(c) = w.get_child_as_recursive(cid, IID_IGZWINBTN) else { return false };
    let Some(b) = btn::as_btn(&*c) else { return false };
    if on {
        b.toggle_on();
    } else {
        b.toggle_off();
    }
    true
}

/// The three-button `switch`es: value 1, 2 or 3 turns on the first, the second or the third and
/// turns off the others, always in ID order; any other value changes nothing.
fn radio3(w: &dyn WinInterface, ids: &[u32; 3], v: u8) {
    if !(1..=3).contains(&v) {
        return;
    }
    for (k, &cid) in ids.iter().enumerate() {
        toggle(w, cid, v as usize == k + 1);
    }
}

impl WinProcInterface for VideoPreferencesWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        VideoPreferencesWinProc::query_interface(self, iid)
    }
    /// Only handles messages for its own window when it is visible, and only message type 3; otherwise returns false. For a type 3 message whose p1 (64-bit) is 0x287259f6 and whose ID is in the handled list, handles the control message. Type 3 always returns true.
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

/// The 64-bit p1 value of the control notification handled in type 3.
pub const MSG_CONTROL_NOTIFY: u64 = 0x2872_59f6;
/// Message posted to the MS2 message manager when video preferences change.
pub const MSG_VIDEO_PREFERENCES_CHANGED: u32 = <msg::PreferencesChanged as MessageId>::ID;
/// OK: applies, or shows the restart warning when the change requires it.
pub const ID_OK: u32 = 0xea57_da59;
/// "Aplicar" (Apply) button.
pub const ID_APPLY: u32 = 0xea57_da6f;
/// Cancel: only ends the dialog.
pub const ID_CANCEL: u32 = 0x6a57_da48;
/// Automatic defaults button.
pub const ID_AUTO: u32 = 0xea5e_99d9;
/// The two warnings in the parent window that OK turns on and off.
pub const ID_RESTART_NOTICE: [u32; 2] = [0x2a57_cb83, 0x2a57_cb84];

/// Mutually exclusive button groups: clicking one turns it on and turns the others in its group off, in ID order.
const RADIO_GROUPS: [&[u32]; 9] =
    [&id::F0D, &id::F0E, &id::F0F, &id::F13, &id::RESOLUTION, &id::F16, &id::DEPTH, &id::F28, &id::F10];

/// IDs handled by the window procedure: 0x6a57da48 + n for each set bit n of 0x13df3ff (n up to 24), plus 0x2b85cfaa, 0x2b85cf9f, 0x2ab6c373 through 0x2ab6c377, 0x0a8b7e00, 0x0b85cf92, 0xab81ded5 through 0xab81ded7, 0xea57da59, 0xea57da6f and 0xea5e99d9. The range check is signed.
fn handles_control(cid: u32) -> bool {
    let s = cid.cast_signed();
    if s > 0x2b85_cf9e {
        let n = cid.wrapping_sub(0x6a57_da48);
        if n <= 0x18 && (0x13d_f3ffu32 >> n) & 1 != 0 {
            return true;
        }
        return cid == 0x2b85_cfaa || cid == 0x2b85_cf9f;
    }
    if s > 0x0a8b_7dff {
        return cid.wrapping_sub(0x2ab6_c373) < 5 || cid == 0x0a8b_7e00 || cid == 0x0b85_cf92;
    }
    if s <= 0xea57_da58u32.cast_signed() {
        return cid.wrapping_add(0x547e_212b) < 3;
    }
    cid == ID_OK || cid == ID_APPLY || cid == ID_AUTO
}

/// The video preferences block of the preferences object. It is passed to the app's apply and
/// automatic-defaults calls, and is read through the av_iface record over that block.
fn video_preferences_of(p: Rc<dyn PreferencesBytes>) -> VideoPreferences {
    VideoPreferences::in_preferences(p)
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

impl VideoPreferencesWinProc {
    /// Handles a click on the control with this ID; the window pointer is not read. Cancel closes the dialog.
    /// Exclusive groups turn on the clicked button and turn off the others.
    /// Apply saves preference options, saves, applies, warns, and closes.
    /// OK does the same when nothing requires a restart (`needs_restart` is zero); otherwise it turns on the parent's warning.
    /// Defaults takes the automatic values (only when preferences are held) and turns the buttons back on.
    /// Always returns true.
    pub fn handle_control_message(&self, cid: u32) -> bool {
        if cid == ID_CANCEL {
            self.end_dialog();
            return true;
        }
        if let Some(group) = RADIO_GROUPS.iter().find(|g| g.contains(&cid)) {
            let w = self.window();
            for &b in *group {
                toggle(&*w, b, b == cid);
            }
            return true;
        }
        match cid {
            ID_APPLY => {
                self.set_preference_options();
                self.apply_and_close();
            }
            ID_OK => {
                self.set_preference_options();
                if self.needs_restart.get() == 0 {
                    self.apply_and_close();
                } else {
                    // No null test in the original for the parent window or the restart warning.
                    for (k, &nid) in ID_RESTART_NOTICE.iter().enumerate() {
                        let parent = self.window().get_parent_win().expect("OK: parent of the window");
                        let n = parent.get_child_window_from_id_recursive(nid).expect("OK: restart warning");
                        n.set_flag(1, k == 0);
                    }
                }
            }
            ID_AUTO => {
                // Without the app, nothing happens.
                if let Some(app) = ctx().try_sc4() {
                    let prefs = self.prefs.borrow().clone();
                    if let Some(p) = prefs {
                        app.get_auto_video_preferences(&mut video_preferences_of(p));
                        self.set_buttons_based_on_preferences();
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Shared path of Apply and OK: saves the preferences through the app, applies the video preferences block,
    /// posts a standard message of type 0x231bbf91, and ends the dialog.
    fn apply_and_close(&self) {
        let app = ctx().sc4();
        app.save_preferences();
        let p = self.prefs.borrow().clone().expect("spPreferences (+0x10)");
        app.apply_video_preferences(&video_preferences_of(p));
        let ms2 = sl_ms2().expect("SL::spMS2");
        ms2.post(&msg::PreferencesChanged::default(), false);
        self.end_dialog();
    }

    /// Writes what the buttons show into the preferences (each button's on state) and records in `needs_restart`
    /// whether a restart is required. `needs_restart` is not zeroed at the start; the resolution assignment may zero it.
    /// The loop runs with v = -1, 0, 1, writing v + 2 for the first one turned on.
    /// The return value is leftover register garbage, so this returns nothing.
    pub fn set_preference_options(&self) {
        let p = self.prefs.borrow().clone().expect("spPreferences (+0x10)");
        let w = self.window();
        let is_on = |cid: u32| -> bool {
            let Some(c) = w.get_child_as_recursive(cid, IID_IGZWINBTN) else { return false };
            btn::as_btn(&*c).is_some_and(av_win::controls::btn::WinBtnInterface::is_on)
        };
        for (k, &cid) in id::F0D.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F0D, k.trunc::<u8>() + 1);
            }
        }
        for (k, &cid) in id::F0E.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F0E, k.trunc::<u8>() + 1);
            }
        }
        for (k, &cid) in id::F0F.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F0F, k.trunc::<u8>() + 1);
            }
        }
        for (k, &cid) in id::F16.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F16, k.trunc::<u8>() + 1);
                if self.initial_option_f16.get() != k.trunc::<u16>() {
                    self.needs_restart.set(1);
                }
            }
        }
        for (k, &cid) in id::F28.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F28, k.trunc::<u8>() + 1);
                break;
            }
        }
        for (k, &cid) in id::F10.iter().enumerate() {
            if is_on(cid) {
                p.set_u8(pref::F10, k.trunc::<u8>() + 1);
            }
        }
        // Sets the option flags from the needs-restart value (`needs_restart`).
        for (cid, v) in [(id::F13[0], 1u8), (id::F13[1], 0u8)] {
            if is_on(cid) {
                p.set_u8(pref::F13, v);
                if self.initial_option_f13.get() != u16::from(v) {
                    self.needs_restart.set(1);
                    p.set_u8(pref::F0C, 1);
                }
            }
        }
        p.set_u8(pref::F11, u8::from(av_win::controls::utils::get_button_toggle_state(&*w, id::F11)));
        // If the button is missing, the option is left unchanged.
        if let Some(c) = w.get_child_as_recursive(id::F12, IID_IGZWINBTN)
            && let Some(b) = btn::as_btn(&*c)
        {
            p.set_u8(pref::F12, u8::from(b.is_on()));
        }
        // `initial_not_f15` keeps whether the flag is not 1: the comparison is inverted.
        if let Some(on) = btn_state(&*w, id::F15) {
            p.set_u8(pref::F15, u8::from(on));
            if self.initial_not_f15.get() != u16::from(!on) {
                self.needs_restart.set(1);
            }
        }
        if let Some(on) = btn_state(&*w, id::F14) {
            p.set_u8(pref::F14, u8::from(on));
            if self.initial_flag_f14.get() != u16::from(on) {
                self.needs_restart.set(1);
            }
        }
        p.set_u8(pref::F18, u8::from(av_win::controls::utils::get_button_toggle_state(&*w, id::F18)));
        for (n, &cid) in id::RESOLUTION.iter().enumerate() {
            if is_on(cid) {
                let (rw, rh) = native_resolution(n);
                // Compares the two u16 fields as ints.
                self.needs_restart.set(u8::from(
                    rw != i32::from(self.initial_width.get()) || rh != i32::from(self.initial_height.get()),
                ));
                p.set_i32(pref::WIDTH, rw);
                p.set_i32(pref::HEIGHT, rh);
            }
        }
        for (&cid, depth) in id::DEPTH.iter().zip([16, 32]) {
            if is_on(cid) {
                p.set_i32(pref::DEPTH, depth);
                if p.i32_at(pref::DEPTH) != i32::from(self.initial_depth.get()) {
                    self.needs_restart.set(1);
                }
            }
        }
    }
}

/// `is_on` of a button found; None without the button (the original writes nothing).
fn btn_state(w: &dyn WinInterface, cid: u32) -> Option<bool> {
    let c = w.get_child_as_recursive(cid, IID_IGZWINBTN)?;
    btn::as_btn(&*c).map(av_win::controls::btn::WinBtnInterface::is_on)
}

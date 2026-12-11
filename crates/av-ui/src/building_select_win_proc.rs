use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::r#gen::as_win_gen;
use av_win::controls::utils;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;

/// Interface ID of the window-procedure interface (`WinProcInterface`).
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// WinGenInterface IID.
pub const IID_IGZWINGEN: u32 = 1401345302;
/// WinBtnInterface IID.
pub const IID_IGZWINBTN: u32 = 34832;
/// The collapsed panel (child of the window).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_PANEL_COLLAPSED: u32 = -1949687613i32 as u32;
/// The expanded panel.
pub const ID_PANEL_EXPANDED: u32 = 734402991;
/// "Change styles every N years" toggle and "all styles at once" toggle.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_BTN_CYCLE: u32 = -876210855i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_BTN_ALL_AT_ONCE: u32 = -339339936i32 as u32;
/// Windows laid out under the cycle button in Init.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_LAYOUT_A: u32 = -876363079i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_LAYOUT_B: u32 = -876210815i32 as u32;
/// The years caption and spinner.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_YEARS_CAPTION: u32 = -1413081719i32 as u32;
pub const ID_YEARS_SPINNER: u32 = 2881885520;
/// The style buttons (their IDs are the style IDs). The retail window has four; a window that lays
/// out more buttons with consecutive IDs after the first gets them all listed and toggled.
pub const ID_STYLE_FIRST: u32 = 8192;
/// End (exclusive) of the four retail style buttons.
pub const ID_STYLE_END: u32 = 8196;
/// Upper bound on style buttons probed in a window, so a malformed layout cannot loop forever.
pub const MAX_STYLE_BUTTONS: u32 = 64;

/// The ID range of the style buttons: the retail four, extended over every consecutive button the
/// window lays out after them (`exists` says whether a button with that ID is present).
pub fn style_button_range(exists: impl Fn(u32) -> bool) -> std::ops::Range<u32> {
    let mut end = ID_STYLE_END;
    while end < ID_STYLE_FIRST + MAX_STYLE_BUTTONS && exists(end) {
        end += 1;
    }
    ID_STYLE_FIRST..end
}

/// Adds the style to the list unless it is already present. Returns whether the list changed.
pub fn add_style(styles: &mut Vec<u32>, style: u32) -> bool {
    if styles.contains(&style) {
        return false;
    }
    styles.push(style);
    true
}

/// Erases the first occurrence of the style. Returns whether the list changed.
pub fn remove_style(styles: &mut Vec<u32>, style: u32) -> bool {
    match styles.iter().position(|&s| s == style) {
        Some(i) => {
            styles.remove(i);
            true
        }
        None => false,
    }
}
/// Command IDs.
pub const ID_TOGGLE_A: i64 = 197530952;
pub const ID_TOGGLE_B: i64 = 734403059;
pub const ID_CMD_CYCLE: i64 = 3418756441;
pub const ID_CMD_COLLAPSE: i64 = 3418756455;
pub const ID_CMD_ALL_AT_ONCE: i64 = 3955627360;
pub const ID_CMD_EXPAND: i64 = 3955628541;
/// Message types.
pub const MSG_CONTROL_NOTIFY: u32 = 3;
/// Message type sent by the years spinner.
pub const MSG_SPINNER: u32 = 0x6828_76c9;
pub const NOTIFY_BUTTON_CLICK: u64 = 0x2872_59f6;
/// Window flag 0x800 cleared by Init.
const FLAG_0X800: u32 = 2048;

fn tract_developer() -> Option<Rc<dyn av_iface::TractDeveloperInterface>> {
    ctx().try_tract_developer()
}

/// The building select window procedure.
/// Holds its reference count and an initialized flag, the window (held with an added reference),
/// the collapsed and expanded panels (each held with an added reference), and whether it is
/// expanded.
pub struct BuildingSelectWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<i32>,
    pub initialized: Cell<bool>,
    pub win: RefCell<Option<WinRef>>,
    pub collapsed: RefCell<Option<WinRef>>,
    pub expanded_panel: RefCell<Option<WinRef>>,
    pub expanded: Cell<bool>,
}

impl BuildingSelectWinProc {
    /// Takes a reference to the window (`AddRef`), starts with no panels, and starts expanded.
    pub fn new(win: Option<WinRef>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            win: RefCell::new(win),
            collapsed: RefCell::new(None),
            expanded_panel: RefCell::new(None),
            expanded: Cell::new(true),
        })
    }
    /// Answers only for the window-procedure interface, not for interface id 1.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZWINPROC
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> i32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. The owning `Rc` frees the object when the count reaches zero, not this method.
    pub fn release(&self) -> i32 {
        let n = self.ref_count.get().wrapping_sub(1).max(0);
        self.ref_count.set(n);
        n
    }

    /// The window stored in `win` (the original uses it without checking).
    fn w(&self) -> WinRef {
        self.win.borrow().clone().expect("cSC4BuildingSelectWinProc without window")
    }
    fn panel(c: &RefCell<Option<WinRef>>) -> WinRef {
        c.borrow().clone().expect("cSC4BuildingSelectWinProc panel")
    }

    /// Init: the first call looks up the two panels by child id, hides the collapsed one and shows the expanded one, becomes the window's procedure, clears flag 0x800 on the window and both panels, and lays out two windows under the fitted cycle button. Every call makes all descendants notify the window. Returns true.
    pub fn init(&self) -> bool {
        if !self.initialized.get() {
            let w = self.w();
            *self.collapsed.borrow_mut() = w.get_child_window_from_id(ID_PANEL_COLLAPSED);
            *self.expanded_panel.borrow_mut() = w.get_child_window_from_id(ID_PANEL_EXPANDED);
            let c = Self::panel(&self.collapsed);
            let e = Self::panel(&self.expanded_panel);
            c.hide_window();
            e.show_window();
            if let Some(g) = as_win_gen(&*w) {
                let me = self.me.upgrade().map(|m| m as Rc<dyn WinProcInterface>);
                g.set_win_proc(me);
            }
            w.set_flag(FLAG_0X800, false);
            c.set_flag(FLAG_0X800, false);
            e.set_flag(FLAG_0X800, false);
            if let Some(bw) = w.get_child_as_recursive(ID_BTN_CYCLE, IID_IGZWINBTN) {
                if let Some(b) = as_btn(&*bw) {
                    b.fit_size_to_content();
                }
                let a = w.get_child_window_from_id(ID_LAYOUT_A);
                let bb = w.get_child_window_from_id(ID_LAYOUT_B);
                if let (Some(a), Some(bb)) = (a, bb) {
                    a.win_move_to(a.get_t(), bw.get_r() + 2);
                    bb.win_move_to(bb.get_t(), a.get_r() + 8);
                }
            }
            self.initialized.set(true);
        }
        let w = self.w();
        utils::set_window_notification_target_recursive(&*w, Some(&w));
        true
    }

    /// Once initialized, stops being the window's procedure and releases the panels. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let w = self.w();
        if let Some(g) = as_win_gen(&*w) {
            g.set_win_proc(None);
        }
        let old = self.collapsed.borrow_mut().take();
        drop(old);
        let old = self.expanded_panel.borrow_mut().take();
        drop(old);
        true
    }

    /// Hides one panel, shows the other and records the state. Returns the result of showing the window.
    pub fn set_expanded(&self, on: bool) -> bool {
        let c = Self::panel(&self.collapsed);
        let e = Self::panel(&self.expanded_panel);
        let r = if on {
            c.hide_window();
            e.show_window()
        } else {
            e.hide_window();
            c.show_window()
        };
        self.expanded.set(on);
        r
    }

    /// Appends the style to the tract developer's active styles unless it is already present.
    pub fn add_active_style(&self, style: u32) {
        let Some(td) = tract_developer() else { return };
        let mut v = td.get_active_styles();
        if add_style(&mut v, style) {
            td.set_active_styles(&v);
        }
    }

    /// Erases the first occurrence of the style and stores the list back. Does nothing when the style is absent.
    pub fn remove_active_style(&self, style: u32) {
        let Some(td) = tract_developer() else { return };
        let mut v = td.get_active_styles();
        if remove_style(&mut v, style) {
            td.set_active_styles(&v);
        }
    }

    /// Reports whether the style is currently active.
    pub fn is_style_active(&self, style: u32) -> bool {
        let Some(td) = tract_developer() else { return false };
        td.get_active_styles().contains(&style)
    }

    /// The ID range of the style buttons this window lays out (at least the retail four).
    pub fn style_buttons(&self) -> std::ops::Range<u32> {
        let w = self.w();
        style_button_range(|id| w.get_child_as_recursive(id, IID_IGZWINBTN).is_some())
    }

    /// With more than one style active, all style buttons are enabled. Otherwise the active style's button is disabled, so the last style cannot be turned off. Returns the result of the last enable or toggle-state call.
    pub fn enable_style_buttons(&self) -> bool {
        let w = self.w();
        let styles = self.style_buttons();
        let mut n: u32 = 0;
        for id in styles.clone() {
            n += u32::from(utils::get_button_toggle_state(&*w, id));
        }
        let mut r = false;
        if n > 1 {
            for id in styles.clone() {
                r = utils::set_window_enabled(&*w, id, true);
            }
            return r;
        }
        for id in styles {
            r = utils::get_button_toggle_state(&*w, id);
            if r {
                r = utils::set_window_enabled(&*w, id, false);
            }
        }
        r
    }

    fn show_years(&self, td: &dyn av_iface::TractDeveloperInterface) {
        let s = format!("{}", td.get_years_between_style_changes());
        utils::set_window_caption(&*self.w(), ID_YEARS_CAPTION, &s);
    }

    /// Refreshes the two mode toggles, the style toggles, the button enabling, the years caption and the spinner from the tract developer, then shows the window.
    pub fn show_window(&self) {
        let td = tract_developer().expect("SL::spTractDeveloper");
        let w = self.w();
        utils::set_button_toggle_state(&*w, ID_BTN_ALL_AT_ONCE, td.is_using_all_styles_at_once());
        utils::set_button_toggle_state(&*w, ID_BTN_CYCLE, !td.is_using_all_styles_at_once());
        for id in self.style_buttons() {
            utils::set_button_toggle_state(&*w, id, self.is_style_active(id));
        }
        self.enable_style_buttons();
        self.show_years(&*td);
        utils::set_spinner_value(&*w, ID_YEARS_SPINNER, td.get_years_between_style_changes());
        w.show_window();
    }

    /// Hides the window and returns the result.
    pub fn hide_window(&self) -> bool {
        self.w().hide_window()
    }

    /// Reports whether the window is visible.
    pub fn is_visible(&self) -> bool {
        self.w().is_visible()
    }
}

/// Shuts down, then releases the window and panels.
impl Drop for BuildingSelectWinProc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl WinProcInterface for BuildingSelectWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        BuildingSelectWinProc::query_interface(self, iid)
    }
    /// Handles the years spinner (message type `0x6828a1c9`, from `ID_YEARS_SPINNER`) by setting the years from its value and refreshing the caption. Button clicks first pass the tutorial filter (blocked: true), then handle style toggles, expand/collapse and the two style modes. Returns false otherwise. The ID is compared as a signed 64-bit value.
    fn do_win_proc_message(&self, _win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type != MSG_CONTROL_NOTIFY {
            if msg.msg_type != MSG_SPINNER || msg.p1 != u64::from(ID_YEARS_SPINNER) {
                return false;
            }
            let td = tract_developer().expect("SL::spTractDeveloper");
            td.set_years_between_style_changes(msg.p2.trunc::<i32>());
            self.show_years(&*td);
            return false;
        }
        if !::av_advisors::tutorial_system::filter_ui_command_message(msg) {
            return true;
        }
        if msg.p1 != NOTIFY_BUTTON_CLICK {
            return false;
        }
        let id = msg.p2.cast_signed();
        let w = self.w();
        if id <= 734403058 {
            if self.style_buttons().contains(&id.trunc::<u32>()) && id >= i64::from(ID_STYLE_FIRST) {
                if msg.p3 == 0 {
                    self.remove_active_style(id.trunc::<u32>());
                } else {
                    self.add_active_style(id.trunc::<u32>());
                }
                self.enable_style_buttons();
                return false;
            }
            if id == ID_TOGGLE_A {
                self.set_expanded(!self.expanded.get());
            }
            return false;
        }
        match id {
            ID_CMD_COLLAPSE => {
                Self::panel(&self.expanded_panel).hide_window();
                Self::panel(&self.collapsed).show_window();
                self.expanded.set(false);
            }
            ID_CMD_EXPAND => {
                Self::panel(&self.collapsed).hide_window();
                Self::panel(&self.expanded_panel).show_window();
                self.expanded.set(true);
            }
            ID_CMD_ALL_AT_ONCE => {
                tract_developer().expect("SL::spTractDeveloper").use_all_styles_at_once(true);
                utils::set_button_toggle_state(&*w, ID_BTN_ALL_AT_ONCE, true);
                utils::set_button_toggle_state(&*w, ID_BTN_CYCLE, false);
            }
            ID_CMD_CYCLE => {
                tract_developer().expect("SL::spTractDeveloper").use_all_styles_at_once(false);
                utils::set_button_toggle_state(&*w, ID_BTN_CYCLE, true);
                utils::set_button_toggle_state(&*w, ID_BTN_ALL_AT_ONCE, false);
            }
            ID_TOGGLE_B => {
                self.set_expanded(!self.expanded.get());
            }
            _ => {}
        }
        false
    }
}

/// Static string constants: this module's copy of the 22 tutorial names and texts, the same ones the tutorial system uses.
pub const STRING_CONSTANTS: [(&str, &str); 22] = ::av_advisors::tutorial_system::SYSTEM_STRING_CONSTANTS;

/// Global initialisation: the percentage constants (zero 0.0, one hundred 1.0) and the string constants above (refcount 0, destroyed at exit). All other constants here are compile-time, so there is nothing to run.
pub fn global_init() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The retail window has exactly four style buttons, so nothing changes for it.
    #[test]
    fn retail_window_keeps_four_style_buttons() {
        assert_eq!(style_button_range(|_| false), ID_STYLE_FIRST..ID_STYLE_END);
    }

    /// A window with eight consecutive style buttons lists all eight.
    #[test]
    fn eight_style_buttons_are_all_listed() {
        let r = style_button_range(|id| id < ID_STYLE_FIRST + 8);
        assert_eq!(r, ID_STYLE_FIRST..ID_STYLE_FIRST + 8);
        assert_eq!(r.len(), 8);
    }

    /// A gap ends the run, and a window answering true for every ID stops at the probe bound.
    #[test]
    fn probing_stops_at_a_gap_and_at_the_bound() {
        assert_eq!(style_button_range(|id| id != ID_STYLE_FIRST + 6).end, ID_STYLE_FIRST + 6);
        assert_eq!(style_button_range(|_| true).end, ID_STYLE_FIRST + MAX_STYLE_BUTTONS);
    }

    /// Eight styles toggle on and off in the active list without truncation or duplicates.
    #[test]
    fn eight_styles_toggle_in_the_active_list() {
        let mut v = Vec::new();
        for id in ID_STYLE_FIRST..ID_STYLE_FIRST + 8 {
            assert!(add_style(&mut v, id));
            assert!(!add_style(&mut v, id), "no duplicate");
        }
        assert_eq!(v.len(), 8);
        assert!(remove_style(&mut v, ID_STYLE_FIRST + 5));
        assert!(!remove_style(&mut v, ID_STYLE_FIRST + 5));
        assert_eq!(v.len(), 7);
        assert!(!v.contains(&(ID_STYLE_FIRST + 5)) && v.contains(&(ID_STYLE_FIRST + 7)));
    }
}

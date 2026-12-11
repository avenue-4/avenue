//! cSLWinLocationSaver: port of the original game module (sheet R1-O0-11).

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::{ISLWinLocationSaver, Object, WinInterface};

/// Third IID that interface answers with `this`.
pub const IID_SL_WIN_LOCATION_SAVER_ALT: u32 = 0xaa60_16b1;

/// The map value, holding a window's saved x and y position.
#[allow(non_camel_case_types, reason = "the original's nested class name")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SLWinLocationSaver_WindowLocationData {
    pub x: i32,
    pub y: i32,
}

/// The window table in the preferences: 200 entries of {id, x, y} (u32 each).
/// (Init reads it, Shutdown writes each entry.)
pub const PREFS_WINDOW_LOCATIONS: usize = 0x4f0;
/// Entries of that table (0xc8).
pub const PREFS_WINDOW_LOCATION_COUNT: usize = 200;

/// The `Preferences` words cSLWinLocationSaver reads and writes: av_iface's typed view of the
/// block (`Preferences`, `SL::spPreferences`).
pub use av_iface::app::PreferencesBytesInterface as WinLocationPreferences;

/// Dropping this destroys the `locations` map and releases the main window (`f10`) when it is set.
pub struct SLWinLocationSaver {
    /// Set by Init, cleared by Shutdown.
    pub initialized: Cell<bool>,
    /// The main window (an `WinInterface`, held with an added reference) kept by Init, read by
    /// RestoreWindowLocation(id), released by Shutdown.
    pub main_window: RefCell<Option<Rc<dyn WinInterface>>>,
    /// A map from u32 ids to `SLWinLocationSaver_WindowLocationData`.
    pub locations: RefCell<BTreeMap<u32, SLWinLocationSaver_WindowLocationData>>,
    /// The object's own `Rc` once [`SLWinLocationSaver::into_rc`] made it: what the interface lookup
    /// hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for SLWinLocationSaver {
    fn default() -> Self {
        Self::new()
    }
}

impl SLWinLocationSaver {
    /// Created with a reference count of 0, not initialized, no main window (null `f10`), and an empty map.
    pub fn new() -> Self {
        Self {
            initialized: Cell::new(false),
            main_window: RefCell::new(None),
            locations: RefCell::new(BTreeMap::new()),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// The object as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }
}

impl Object for SLWinLocationSaver {
    // Answers the interface IDs 0xaa601692, 1 and 0xaa6016b1 with `this`, adding a reference.
    framework::interfaces! { SLWinLocationSaver {
        dyn ISLWinLocationSaver,
        dyn Object,
        id IID_SL_WIN_LOCATION_SAVER_ALT => |o| o.me.upgrade().map(|m| m as framework::DynObj),
    } }

    // `AddRef` and `Release` do nothing beyond the count, which the `Rc` manages; there is no action on last release.
}

impl ISLWinLocationSaver for SLWinLocationSaver {
    /// Runs once. Records the main window from the game application object, then for each preferences entry (up to 200, stopping at the first id 0) saves that window's location by id.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        let app = ctx().sc4();
        let w = app.get_main_window();
        *self.main_window.borrow_mut() = w;
        let prefs = app.get_preferences();
        let mut i = 0;
        while i < PREFS_WINDOW_LOCATION_COUNT {
            let off = PREFS_WINDOW_LOCATIONS + i * 12;
            let id = prefs.u32_at(off);
            if id == 0 {
                break;
            }
            self.save_window_location_by_id(
                id,
                prefs.u32_at(off + 4).cast_signed(),
                prefs.u32_at(off + 8).cast_signed(),
            );
            i += 1;
        }
        self.initialized.set(true);
        true
    }

    /// Runs once after init. Releases the main window and, when preferences are available, writes the map in key order into the 200-entry preferences table as {id, x, y} records, zeroing the entries after the last one.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        drop(self.main_window.borrow_mut().take());
        if let Some(any) = ctx().try_preferences() {
            let prefs = any;
            let map = self.locations.borrow();
            let mut it = map.iter();
            for i in 0..PREFS_WINDOW_LOCATION_COUNT {
                let off = PREFS_WINDOW_LOCATIONS + i * 12;
                let (id, x, y) = match it.next() {
                    Some((&k, d)) => (k, d.x.cast_unsigned(), d.y.cast_unsigned()),
                    None => (0, 0, 0),
                };
                prefs.set_u32(off, id);
                prefs.set_u32(off + 4, x);
                prefs.set_u32(off + 8, y);
            }
        }
        self.initialized.set(false);
        true
    }

    /// Returns false for `None`; otherwise saves the window's id and left/top position by id.
    fn save_window_location(&self, win: Option<&Rc<dyn WinInterface>>) -> bool {
        let Some(w) = win else {
            return false;
        };
        let id = w.get_id();
        let l = w.get_l();
        let t = w.get_t();
        self.save_window_location_by_id(id, l, t)
    }

    /// Id 0 is rejected (false); otherwise stores {x, y} for the id in the map.
    fn save_window_location_by_id(&self, id: u32, x: i32, y: i32) -> bool {
        if id == 0 {
            return false;
        }
        let mut m = self.locations.borrow_mut();
        let d = m.entry(id).or_default();
        d.x = x;
        d.y = y;
        true
    }

    /// Returns false for `None`; otherwise looks up the saved location by the window's id using the by-id lookup.
    fn get_window_restore_location(
        &self,
        win: Option<&Rc<dyn WinInterface>>,
        out_x: &mut i32,
        out_y: &mut i32,
        use_parent: bool,
    ) -> bool {
        let Some(w) = win else {
            return false;
        };
        self.get_window_restore_location_by_id(w.get_id(), out_x, out_y, use_parent)
    }

    /// Returns the saved {x, y} for the id through the output parameters; id 0 or an unsaved id returns false. The bool argument is ignored.
    fn get_window_restore_location_by_id(&self, id: u32, out_x: &mut i32, out_y: &mut i32, _a3: bool) -> bool {
        if id == 0 {
            return false;
        }
        match self.locations.borrow().get(&id) {
            Some(d) => {
                *out_x = d.x;
                *out_y = d.y;
                true
            }
            None => false,
        }
    }

    /// Returns false for `None` or when no location is saved. When the bool flag is false, the window moves straight to the saved place. When it is true and the window has a parent, the saved place is used only if it fits inside the parent: `x <= parentW - 8`, `winW + x >= 8`, `y <= parentH - 8` and `winH + y > 7` (32-bit signed, wrapping). Otherwise the window goes to (8, 8). With no parent nothing is moved. Returns true.
    fn restore_window_location(&self, win: Option<&Rc<dyn WinInterface>>, use_parent: bool) -> bool {
        let Some(w) = win else {
            return false;
        };
        let (mut x, mut y) = (0i32, 0i32);
        if !self.get_window_restore_location_by_id(w.get_id(), &mut x, &mut y, use_parent) {
            return false;
        }
        if !use_parent {
            w.win_move_to(x, y);
            return true;
        }
        let Some(parent) = w.get_parent_win() else {
            return true;
        };
        let pw = parent.get_w();
        let ph = parent.get_h();
        let ww = w.get_w();
        let wh = w.get_h();
        if x <= pw.wrapping_sub(8) && ww.wrapping_add(x) >= 8 && y <= ph.wrapping_sub(8) && wh.wrapping_add(y) > 7 {
            w.win_move_to(x, y);
        } else {
            w.win_move_to(8, 8);
        }
        true
    }

    /// Id 0 returns false. Looks up the child window with this id recursively under the main window; if none is found, returns false, otherwise restores that window via the window overload.
    fn restore_window_location_by_id(&self, id: u32, use_parent: bool) -> bool {
        if id == 0 {
            return false;
        }
        let main = self.main_window.borrow().clone().expect("RestoreWindowLocation(id): no main window (+0x10 null)");
        let Some(w) = main.get_child_window_from_id_recursive(id) else {
            return false;
        };
        self.restore_window_location(Some(&w), use_parent)
    }
}

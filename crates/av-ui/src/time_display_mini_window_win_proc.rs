//! Window procedure for the small clock window that shows the system time.
//! `DoModelessWin` creates the window from the script and fills in its window generator, text control and language manager.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::r#gen::WinGenInterface;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface};

/// First parameter value that identifies a click on the close button.
pub const MSG_BUTTON_P1: u64 = 678_582_774;
pub const CLOSE_BUTTON_ID: u64 = 1_119_339_350;
/// Message type IDs for the timer tick and for the close button.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_TICK: u32 = (-1_564_505_395i32) as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_CLOSE: u32 = (-1_564_505_391i32) as u32;

/// Clock value in seconds since the reference date. Returns 0 if the Julian day is 0; otherwise `(jday - ref_jday) * 86400 + seconds of the day`, using 32-bit arithmetic.
pub fn seconds_since_ref(jday: u32, ref_jday: u32, secs_of_day: u32) -> u32 {
    if jday == 0 { 0 } else { jday.wrapping_sub(ref_jday).wrapping_mul(86400).wrapping_add(secs_of_day) }
}

/// `(hour, minute)` of `UpdateTimeDisplay`: `v % 86400 / 3600` and `v % 3600 / 60` (unsigned).
pub fn hour_minute(v: u32) -> (u32, u32) {
    (v % 86400 / 3600, v % 3600 / 60)
}

/// Julian day of today's date, taken from `localtime(time(0))`.
fn date_default_jday() -> u32 {
    framework::date::JulianDate::today().jday()
}

/// Reference date for the clock: year 0, which counts from Julian day 2415386.
fn ref_date_jday() -> u32 {
    framework::date::JulianDate::from_day_year(0, 0).jday()
}

/// Writes the byte at `SL::spPreferences + off` (the original does not check for null).
pub(crate) fn preferences_set_u8(off: usize, v: u8) {
    ctx().preferences().set_u8(off, v);
}

/// The `u32` at `SL::spPreferences + off`.
pub(crate) fn preferences_u32(off: usize) -> u32 {
    ctx().preferences().u32_at(off)
}

/// Writes the `u32` at `SL::spPreferences + off`.
pub(crate) fn preferences_set_u32(off: usize, v: u32) {
    ctx().preferences().set_u32(off, v);
}

pub struct TimeDisplayMiniWindowWinProc {
    pub ref_count: Cell<u32>,
    pub initialized: Cell<bool>,
    /// The window interface of the window.
    pub window: RefCell<Option<Rc<dyn WinGenInterface>>>,
    /// Text control that shows the time. Its caption is set through `set_caption` on the same window.
    pub text: RefCell<Option<av_win::win::WinRef>>,
    /// The language manager, which provides the language utility used by `UpdateTimeDisplay`.
    /// Unlike the original game, the port's language manager is not a COM object.
    /// `UpdateTimeDisplay` instead uses the `GetLanguageUtility(0)` object installed in av_win
    /// (`value_support::language_utility`), which is the same object the manager provides.
    pub language_manager: RefCell<Option<Rc<dyn av_win::controls::ime::LanguageManagerInterface>>>,
    /// The timer, of unit 5.
    pub timer: av_win::controls::value_support::Timer,
    /// The last displayed value.
    pub last_time: Cell<u32>,
}

impl Default for TimeDisplayMiniWindowWinProc {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeDisplayMiniWindowWinProc {
    /// Creates the window proc with its window handles zeroed, a timer created with argument 5, and the stored date set from today's date (Julian day 0 gives 0). Starts the timer.
    pub fn new() -> Self {
        let jday = date_default_jday();
        let t = Self {
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            window: RefCell::new(None),
            text: RefCell::new(None),
            language_manager: RefCell::new(None),
            timer: av_win::controls::value_support::Timer::new(5),
            last_time: Cell::new(0),
        };
        t.last_time.set(if jday == 0 { 0 } else { seconds_since_ref(jday, ref_date_jday(), 0) });
        t.timer.start();
        t
    }

    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count. Destruction happens when the owning `Rc` is dropped, not here.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }

    pub fn init(&self) -> bool {
        if !self.initialized.get() {
            self.initialized.set(true);
        }
        true
    }

    /// Saves the window's position through the location saver, clears preference byte 1262, releases the window generator and text control, and detaches the window procedure.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let w = self.window.borrow().clone().expect("+0x10");
        let saver = ctx().win_location_saver();
        saver.save_window_location(w.as_igz_win().as_ref());
        // Clears the preference byte at index 1262.
        preferences_set_u8(1262, 0);
        // Releases the window and the text handle, then clears the window procedure.
        drop(self.window.borrow_mut().take());
        drop(self.text.borrow_mut().take());
        w.set_win_proc(None);
        true
    }

    /// For a modal window (flag 4096), posts message 15 with value 1 through the window manager. Otherwise the parent deletes the window as a child.
    /// Then calls shutdown.
    pub fn end_dialog(&self) {
        let Some(wgen) = self.window.borrow().clone() else { return };
        self.add_ref();
        let w = wgen.as_igz_win().expect("AsIGZWin");
        let wm = w.get_window_manager();
        if w.get_flag(4096) {
            wm.expect("cIGZWinMgr").win_msg_post(15, w.win().handle(), 1);
        } else {
            let parent = w.get_parent_win().expect("GetParentWin");
            parent.child_delete(&w);
        }
        self.shutdown();
        self.release();
    }

    /// Reads the local time and builds the date (month + 1, day, year + 1900) and the seconds since the reference date.
    /// If the value changed, sets the text to `MakeTimeString(h, m, -1)` from the language utility, formatted from hours and minutes.
    pub fn update_time_display(&self) {
        let clock = framework::class_registry::SystemClock;
        use framework::class_registry::GuidClock;
        let tm = clock.local(clock.now());
        let date = framework::date::JulianDate::new(tm.mon.wrapping_add(1), tm.mday, tm.year.wrapping_add(1900));
        let secs = tm.hour.wrapping_mul(3600).wrapping_add(tm.sec.wrapping_add(tm.min.wrapping_mul(60)));
        let v = seconds_since_ref(date.jday(), ref_date_jday(), secs);
        if self.last_time.get() == v {
            return;
        }
        self.last_time.set(v);
        let mut s = framework::EngineString::new();
        let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
        let (h, m) = hour_minute(v);
        lu.make_time_string(h.cast_signed(), m.cast_signed(), -1, &mut s);
        let text = self.text.borrow().clone().expect("+0x18 (unchecked)");
        text.set_caption(s.as_str());
    }
}

impl Drop for TimeDisplayMiniWindowWinProc {
    /// Releasing the timer and the window fields happens through their own `Drop` implementations.
    fn drop(&mut self) {}
}

impl WinProcInterface for TimeDisplayMiniWindowWinProc {
    /// Returns true only when the requested interface ID is 0x22e85d8e.
    fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == 0x22e8_5d8e
    }

    /// Button parameter value 3 (the close button) calls `end_dialog` and returns true. The same value also falls through to the tick handling.
    /// The close message calls `shutdown` and returns false.
    /// On tick, every 2 units it calls `update_time_display` and pulls the window to the front.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        match msg.msg_type {
            3 => {
                if msg.p1 == MSG_BUTTON_P1 && msg.p2 == CLOSE_BUTTON_ID {
                    self.end_dialog();
                    return true;
                }
            }
            MSG_TICK => {}
            MSG_CLOSE => {
                self.shutdown();
                return false;
            }
            _ => return false,
        }
        if self.timer.get_elapsed_time() >= 2 {
            self.timer.restart();
            self.update_time_display();
        }
        win.pull_to_front();
        false
    }
}

#[cfg(test)]
mod tests;

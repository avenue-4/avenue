//! A periodic or one-shot callback timer built on `SDL_AddTimer`, provided through [`crate::mac::sdl_timer`] and pumped by the sound system's pump, which stands in for SDL's timer thread. The fade-volume steps use it.
//! Defaults: resolution 100, period 1000 ms. The resolution is stored but never used by this implementation. Starting periodically with a period of 0 keeps the previous period, and fails while the timer is running or when no callback is set.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::mac::sdl_timer::{self, SdlTimerCallback};

/// SetCallbackFunction(void (*)(void*), void*): the function and its data
/// become one closure here.
pub type TimerCallback = Rc<dyn Fn()>;

pub struct CallbackTimer {
    /// The callback function and the data passed to it.
    callback: RefCell<Option<TimerCallback>>,
    /// (100)
    resolution: Cell<u32>,
    /// (1000)
    period: Cell<u32>,
    /// Whether the timer is running, and whether it is one-shot.
    running: Cell<bool>,
    one_shot: Cell<bool>,
    /// SDL timer id (0 = none).
    timer_id: Cell<i32>,
}

impl CallbackTimer {
    pub fn new() -> Rc<Self> {
        Rc::new(CallbackTimer {
            callback: RefCell::new(None),
            resolution: Cell::new(100),
            period: Cell::new(1000),
            running: Cell::new(false),
            one_shot: Cell::new(false),
            timer_id: Cell::new(0),
        })
    }

    /// `SetCallbackFunction` (f50).
    pub fn set_callback_function(&self, f: Option<TimerCallback>) {
        *self.callback.borrow_mut() = f;
    }

    /// `SetResolution` (f10): stores; restarts a running timer.
    pub fn set_resolution(self: &Rc<Self>, r: u32) -> bool {
        self.resolution.set(r);
        self.restart_if_running();
        true
    }
    pub fn get_resolution(&self) -> u32 {
        self.resolution.get()
    }

    /// `SetPeriod` (f20): stores; restarts a running timer.
    pub fn set_period(self: &Rc<Self>, p: u32) -> bool {
        self.period.set(p);
        self.restart_if_running();
        true
    }
    pub fn get_period(&self) -> u32 {
        self.period.get()
    }

    /// SetResolution/SetPeriod on a running timer: Stop, then `StartOneShot`
    /// or `StartPeriodic` depending on the one-shot flag read AFTER Stop
    /// cleared it, so it always restarts as periodic (as in the binary).
    fn restart_if_running(self: &Rc<Self>) {
        if self.running.get() {
            self.stop();
            if self.one_shot.get() {
                self.start_one_shot(0);
            } else {
                self.start_periodic(0);
            }
        }
    }

    fn start(self: &Rc<Self>, period: u32, one_shot: bool) -> bool {
        if self.running.get() || self.callback.borrow().is_none() {
            return false;
        }
        if period != 0 {
            self.period.set(period);
        }
        self.running.set(true);
        self.one_shot.set(one_shot);
        let target: Rc<dyn SdlTimerCallback> = self.clone();
        let id = sdl_timer::add_timer(self.period.get(), Rc::downgrade(&target));
        self.timer_id.set(id);
        if id != 0 {
            return true;
        }
        self.running.set(false);
        self.one_shot.set(false);
        false
    }

    /// StartPeriodic(period, unknown) (f30); the Object is always null
    /// in Freshness and is not modelled.
    pub fn start_periodic(self: &Rc<Self>, period: u32) -> bool {
        self.start(period, false)
    }

    /// StartOneShot(period, unknown) (f38).
    pub fn start_one_shot(self: &Rc<Self>, period: u32) -> bool {
        self.start(period, true)
    }

    /// Stop (f40): `SDL_RemoveTimer`.
    pub fn stop(&self) -> bool {
        let id = self.timer_id.get();
        if id == 0 {
            return true;
        }
        self.running.set(false);
        self.one_shot.set(false);
        sdl_timer::remove_timer(id);
        self.timer_id.set(0);
        true
    }

    /// `IsRunning` (f48).
    pub fn is_running(&self) -> bool {
        self.running.get()
    }
}

impl SdlTimerCallback for CallbackTimer {
    /// A one-shot timer clears its flags before calling the callback. It returns 0 (meaning remove the timer) for one-shot timers, and the interval otherwise.
    fn on_timer(&self, interval: u32) -> u32 {
        let one = self.one_shot.get();
        if one {
            self.running.set(false);
            self.one_shot.set(false);
        }
        let cb = self.callback.borrow().clone();
        if let Some(cb) = cb {
            cb();
        }
        if one { 0 } else { interval }
    }
}

impl Drop for CallbackTimer {
    /// ~CallbackTimer: Stop.
    fn drop(&mut self) {
        let id = self.timer_id.get();
        if id != 0 {
            sdl_timer::remove_timer(id);
        }
    }
}

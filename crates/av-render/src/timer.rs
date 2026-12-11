//! Timer that reads the SDL tick counter. Start and accumulated times are kept in milliseconds, and `get_elapsed_time` reports microseconds, with the ×1000 done in 32 bits.
//! It lives in this crate because the renderer, the city and the views all share it, and the hour clock re-exports it. It is expected to move down to `framework` once av_lib's `TimerStream` impl can use it.

use framework::cast::*;
use std::cell::Cell;

thread_local! {
    /// Fake clock for the tests. When set, it replaces the SDL tick read.
    static FAKE_TICKS: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Fixes the `SDL_GetTicks` of this thread's [`Timer`] (tests); `None` goes back to the real clock.
pub fn set_fake_ticks(t: Option<u32>) {
    FAKE_TICKS.with(|c| c.set(t));
}

/// `SDL_GetTicks`: ms since the first call.
pub fn sdl_get_ticks() -> u32 {
    if let Some(t) = FAKE_TICKS.with(std::cell::Cell::get) {
        return t;
    }
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::sdl_get_ticks()
}

/// Timer state: the unit, the start time in ticks (0 means the timer is stopped), and the time
/// accumulated so far in milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timer {
    pub units: u32,
    pub start: u64,
    pub elapsed: u64,
}

impl Timer {
    /// Creates a stopped timer with zeroed times for the given units.
    pub fn new(units: u32) -> Self {
        Timer { units, start: 0, elapsed: 0 }
    }
    /// Returns the elapsed time. Unit 3 gives milliseconds × 1000 computed in 32 bits, unit 4 gives milliseconds, and any other unit gives 0.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut total = self.elapsed;
        if self.start != 0 {
            total = total.wrapping_sub(self.start).wrapping_add(u64::from(sdl_get_ticks()));
        }
        let ms = total.trunc::<u32>();
        match self.units {
            3 => ms.wrapping_mul(1000),
            4 => ms,
            _ => 0,
        }
    }
    /// Restarts the timer.
    pub fn restart(&mut self) {
        self.start = u64::from(sdl_get_ticks());
        self.elapsed = 0;
    }
    /// Zeroes the start time and the accumulated time.
    pub fn reset(&mut self) {
        self.start = 0;
        self.elapsed = 0;
    }
    /// Starts the timer. It overwrites the start time even while the timer is already running.
    pub fn start(&mut self) {
        self.start = u64::from(sdl_get_ticks());
    }
    /// Stops the timer.
    pub fn stop(&mut self) {
        if self.start == 0 {
            return;
        }
        let delta = u64::from(sdl_get_ticks()).wrapping_sub(self.start);
        self.elapsed = self.elapsed.wrapping_add(delta);
        self.start = 0;
    }
}

impl ::av_lib::load_save_help::TimerStream for Timer {
    fn reset(&mut self) {
        Timer::reset(self);
    }
    fn set_units(&mut self, units: u32) {
        self.units = units;
    }
    fn set_elapsed_time(&mut self, t: u64) {
        self.elapsed = t;
    }
    fn stop(&mut self) {
        Timer::stop(self);
    }
    fn start(&mut self) {
        Timer::start(self);
    }
    fn get_units(&self) -> u32 {
        self.units
    }
    fn get_elapsed_time(&self) -> u64 {
        u64::from(Timer::get_elapsed_time(self))
    }
    fn is_timer_running(&self) -> bool {
        self.start != 0
    }
}
